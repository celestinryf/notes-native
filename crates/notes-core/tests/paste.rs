use notes_core::html_markdown::{Converted, html_to_markdown};
use notes_core::live_edit::{History, replace};
use notes_core::markdown::{Block, BlockKind, parse, parse_with_tags};
use notes_core::paste::{follow, place_markdown, takes_only_text};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

const TWO_BLOCKS: &str = "<h2>Plan</h2><ul><li>a<li>b</ul>";
const TABLE: &str = "<table><tr><td>a<td>b<tr><td>1<td>2</table>";

fn converted(html: &str) -> Converted {
    html_to_markdown(html).unwrap_or_else(|| panic!("{html} was refused"))
}

fn pasted(marked: &str, html: &str) -> String {
    let start = marked.find('|').unwrap_or_else(|| panic!("{marked:?} marks the caret"));
    let rest = marked[start + 1..].replacen('|', "", 1);
    let end = marked[start + 1..].find('|').map_or(start, |at| start + at);
    let text = format!("{}{rest}", &marked[..start]);
    let edit = place_markdown(&text, &parse(&text), &(start..end), &converted(html)).unwrap_or_else(|| panic!("{html} does not fit in {marked:?}"));
    let mut after = edit.apply(&text);
    assert_eq!(edit.selection.start, edit.selection.end);
    after.insert(edit.selection.end, '|');
    after
}

#[test]
fn words_with_marks_go_into_the_line() {
    assert_eq!(pasted("Water | today", "<b>beds</b>"), "Water **beds**| today");
    assert_eq!(pasted("Water |the|", "<b>beds</b>"), "Water **beds**|");
    assert_eq!(pasted("- one |", "<i>a</i><br>b"), "- one *a*\\\n  b|");
    assert_eq!(pasted("# one |", "<i>a</i><br>b"), "# one *a* b|", "a heading is one line");
    assert_eq!(pasted("- [x]| one", "<b>a</b>"), "- [x] **a**|one", "the box keeps its space");
    assert_eq!(pasted("> one |", "<i>a</i><br>b"), "> one *a*\\\n> b|");
}

#[test]
fn words_whose_marks_would_break_beside_the_text_are_not_placed() {
    for (note, at, html) in
        [("**a**", 5, "<b>a</b>"), ("`a`", 3, "<code>a</code>"), ("*a*", 0, "<i>a</i>"), ("foo", 0, "<b>Note:</b>"), ("1", 1, "<span>. <b>x</b></span>"), ("~~a~~", 5, "<s>a</s>")]
    {
        assert_eq!(place_markdown(note, &parse(note), &(at..at), &converted(html)), None, "{html} at {at} of {note}");
    }
    assert_eq!(pasted("**a** |", "<b>a</b>"), "**a** **a**|");
    assert_eq!(pasted("a|b", "<b>x</b>"), "a**x**|b");
    assert_eq!(pasted("$x$ [[n]] |", "<b>$1</b><br><code>$2</code>"), "$x$ [[n]] **$1**\\\n`$2`|");
}

#[test]
fn one_paragraph_of_a_megabyte_is_placed_without_reading_it_again() {
    let html = format!("<p>{}</p>", "Water the <b>beds</b> before noon and more words go here. ".repeat(18_000));
    let long = converted(&html);
    assert!(long.one_paragraph && long.markdown.matches("**beds**").count() == 18_000);
    assert_eq!(place_markdown("", &[], &(0..0), &long).map(|edit| edit.text), Some(long.markdown.clone()));
    assert_eq!(place_markdown("a", &parse("a"), &(1..1), &long), None);
}

#[test]
fn blocks_get_lines_of_their_own() {
    assert_eq!(pasted("|", TWO_BLOCKS), "## Plan\n\n- a\n- b|");
    assert_eq!(pasted("one\n\n|\n\ntwo", TWO_BLOCKS), "one\n\n## Plan\n\n- a\n- b|\n\ntwo");
    assert_eq!(pasted("one | two", TWO_BLOCKS), "one\n\n## Plan\n\n- a\n- b|\n\ntwo");
    assert_eq!(pasted("one |x| two", TWO_BLOCKS), "one\n\n## Plan\n\n- a\n- b|\n\ntwo");
    assert_eq!(pasted("|one", TABLE), "| a | b |\n| --- | --- |\n| 1 | 2 ||\n\none");
    assert_eq!(pasted("one\n|\ntwo", TWO_BLOCKS), "one\n\n## Plan\n\n- a\n- b|\n\ntwo");
    assert_eq!(pasted("# one|", TWO_BLOCKS), "# one\n\n## Plan\n\n- a\n- b|");
}

#[test]
fn blocks_stay_inside_the_quote_or_item_they_are_put_in() {
    assert_eq!(pasted("> one|", TWO_BLOCKS), "> one\n>\n> ## Plan\n>\n> - a\n> - b|");
    assert_eq!(pasted("- one|\n- two", TWO_BLOCKS), "- one\n\n  ## Plan\n\n  - a\n  - b|\n\n- two");
    assert_eq!(pasted("10. one|", TWO_BLOCKS), "10. one\n\n    ## Plan\n\n    - a\n    - b|");
    assert_eq!(pasted("- a\n  - > b|", TWO_BLOCKS), "- a\n  - > b\n    >\n    > ## Plan\n    >\n    > - a\n    > - b|");
    assert_eq!(pasted("- [ ] one|", TWO_BLOCKS), "- [ ] one\n\n  ## Plan\n\n  - a\n  - b|");
}

#[test]
fn a_list_pasted_into_an_empty_item_takes_its_place() {
    let list = "<ul><li>x<ul><li>y</ul><li>z</ul>";
    assert_eq!(pasted("- one\n- |", list), "- one\n- x\n  - y\n- z|");
    assert_eq!(pasted("- one\n  - a\n  - |\n- two", list), "- one\n  - a\n  - x\n    - y\n  - z|\n- two");
    assert_eq!(pasted("> - |", list), "> - x\n>   - y\n> - z|");
    assert_eq!(pasted("- [ ] |", list), "- x\n  - y\n- z|");
    assert_eq!(pasted("-|", list), "- x\n  - y\n- z|");
}

#[test]
fn code_tables_and_front_matter_take_only_text() {
    let note = "---\ntags: a\n---\n\none **two** `code` [link](https://a.b) $x$\n\n```\nfence\n```\n\n| a | b |\n| - | - |\n| c | d |\n\n$$\nx\n$$\n\n<div>\nraw\n</div>\n\nlast";
    let blocks = parse(note);
    for inside in ["tags", "ode`", "ink](", "x$\n", "ence", "c |", "x\n$$", "raw"] {
        let at = note.find(inside).unwrap_or_else(|| panic!("{inside}"));
        assert!(takes_only_text(note, &blocks, &(at..at)), "{inside}");
    }
    for outside in ["one", "wo**", " `code", "last"] {
        let at = note.find(outside).unwrap_or_else(|| panic!("{outside}"));
        assert!(!takes_only_text(note, &blocks, &(at..at)), "{outside}");
    }
}

#[test]
fn a_paste_is_its_own_undo_step() {
    let mut history = History::default();
    let typed = replace(&(0..0), "a");
    history.record("", &typed, &(0..0));
    let paste = replace(&(1..1), "b");
    history.record_alone("a", &paste, &(1..1));
    let more = replace(&(2..2), "c");
    history.record("ab", &more, &(2..2));
    let undone: Vec<_> = std::iter::from_fn(|| history.undo()).map(|edit| edit.range).collect();
    assert_eq!(undone, [2..3, 1..2, 0..1]);
}

#[test]
fn a_waiting_paste_keeps_its_place_through_edits() {
    for (target, edited, inserted, wanted) in [
        (5..5, 5..5, 3, 5..5),
        (5..5, 2..3, 0, 4..4),
        (5..5, 5..7, 1, 5..5),
        (5..8, 5..5, 2, 7..10),
        (5..8, 8..9, 2, 5..8),
        (5..8, 5..8, 1, 5..5),
        (5..8, 6..12, 1, 6..6),
        (5..8, 0..6, 1, 0..0),
    ] {
        assert_eq!(follow(&target, &edited, inserted), wanted, "{target:?} {edited:?} {inserted}");
    }
}

const NOTES: &[&str] = &["one two", "- a\n- b", "- a\n  - b\n\n  c", "> a\n> b", "> - a\n>\n> b", "1. a\n2. b", "# head", "", "- ", "a\\\nb", "- [x] done", "***", "> > deep"];

fn kinds(block: &Block) -> String {
    match &block.kind {
        BlockKind::BulletList { .. } => "list".to_owned(),
        other => format!("{other:?}"),
    }
}

fn holds_in_a_row(blocks: &[Block], wanted: &[String]) -> bool {
    let here: Vec<String> = blocks.iter().map(kinds).collect();
    here.windows(wanted.len()).any(|found| found == wanted) || blocks.iter().any(|b| holds_in_a_row(&b.children, wanted))
}

proptest! {
    #![proptest_config(Config { cases: 4000, rng_seed: RngSeed::Fixed(1742), failure_persistence: None, ..Config::default() })]

    #[test]
    fn pasted_blocks_stay_whole_wherever_they_land(parts in prop::collection::vec(prop::sample::select(NOTES), 1..4), at in any::<prop::sample::Index>(), length in 0..6usize) {
        let note = parts.join("\n\n");
        let blocks = parse(&note);
        let start = at.index(note.len() + 1);
        let end = (start + length).min(note.len());
        prop_assume!(!takes_only_text(&note, &blocks, &(start..end)));
        let paste = converted("<h3>Head</h3><pre>x\n\ny</pre><table><tr><td>a<td>b</table><p>end</p>");
        let edit = place_markdown(&note, &blocks, &(start..end), &paste).expect("blocks always fit");
        prop_assert_eq!(&edit.apply(&note)[..edit.range.start], &note[..edit.range.start]);
        let after = edit.apply(&note);
        let wanted: Vec<String> = parse(&paste.markdown).iter().map(kinds).collect();
        prop_assert_eq!(wanted.len(), 4);
        prop_assert!(holds_in_a_row(&parse(&after), &wanted), "{:?} at {}..{} became\n{}", note, start, end, after);
    }
}

#[test]
fn words_between_a_pair_of_tags_take_formatting_and_the_tags_themselves_only_text() {
    let text = "a <u>word</u> b<br>c";
    let blocks = parse_with_tags(text);
    let only_text: Vec<usize> = (0..=text.len()).filter(|&at| takes_only_text(text, &blocks, &(at..at))).collect();
    assert_eq!(only_text, [3, 4, 10, 11, 12, 16, 17, 18]);
    let edit = place_markdown(text, &blocks, &(7..7), &converted("<b>x</b> y")).expect("an edit");
    assert_eq!(edit.apply(text), "a <u>wo**x** yrd</u> b<br>c");
}

use std::ops::Range;

use notes_core::markdown::{Block, BlockKind, Inline, InlineKind, parse};
use proptest::prelude::*;

const PIECES: &[&str] = &[
    "plan",
    "café",
    "日本語",
    "🎉",
    "👍🏽",
    "e\u{301}",
    " ",
    "  ",
    "\t",
    "\n",
    "\n\n",
    "\r\n",
    "\r",
    "*",
    "**",
    "_",
    "__",
    "~~",
    "~",
    "`",
    "``",
    "[",
    "]",
    "(",
    ")",
    "!",
    "<",
    ">",
    "&amp;",
    "&#35;",
    "\\",
    "\\*",
    "\\$",
    "$",
    "$$",
    "#",
    "## ",
    "- ",
    "* ",
    "+ ",
    "1. ",
    "3) ",
    "- [ ] ",
    "- [x] ",
    "> ",
    ">",
    "```",
    "~~~",
    "    ",
    "|",
    "| a | b |\n| --- | :-: |\n",
    "---",
    "[[Note]]",
    "[[a|b]]",
    "![[pic.png]]",
    "[[x]](y)",
    "$x^2$",
    "$$\\sum$$",
    "$$\nx\n$$",
    "[link](u \"t\")",
    "![alt](p.png)",
    "![a](my pic.png)",
    "<span>",
    "</span>",
    "<div>\n",
    "<!-- c -->",
    "<https://x.y>",
    "[ref]: /u\n",
    "[ref]",
    "\u{0}",
    "\u{A0}",
    "\u{2028}",
    "---\ntitle: x\n---\n",
];

fn note() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(PIECES), 0..40).prop_map(|p| p.concat())
}

fn check_inside(range: &Range<usize>, outer: &Range<usize>, note: &str, what: &str) -> Result<(), TestCaseError> {
    prop_assert!(range.start <= range.end, "{what} {range:?} is reversed in {note:?}");
    prop_assert!(outer.start <= range.start && range.end <= outer.end, "{what} {range:?} is outside {outer:?} in {note:?}");
    prop_assert!(note.is_char_boundary(range.start) && note.is_char_boundary(range.end), "{what} {range:?} splits a character in {note:?}");
    Ok(())
}

fn check_tiles(note: &str, whole: &Range<usize>, parts: &mut Vec<Range<usize>>, what: &str) -> Result<(), TestCaseError> {
    parts.sort_by_key(|r| (r.start, r.end));
    let mut at = whole.start;
    for p in parts.iter() {
        prop_assert_eq!(p.start, at, "{} {:?} leaves a gap or overlap at {} among {:?} in {:?}", what, whole, at, parts, note);
        at = p.end;
    }
    prop_assert_eq!(at, whole.end, "{} {:?} is not covered to its end by {:?} in {:?}", what, whole, parts, note);
    Ok(())
}

fn check_inline(i: &Inline, note: &str) -> Result<(), TestCaseError> {
    for m in &i.marks {
        check_inside(m, &i.range, note, "mark")?;
    }
    for c in &i.children {
        check_inside(&c.range, &i.range, note, "inline child")?;
        check_inline(c, note)?;
    }
    let leaf = matches!(
        i.kind,
        InlineKind::Text { .. }
            | InlineKind::SoftBreak
            | InlineKind::HardBreak
            | InlineKind::Code { .. }
            | InlineKind::Math { .. }
            | InlineKind::EscapedDollar
            | InlineKind::WikiLink { .. }
            | InlineKind::Html { .. }
            | InlineKind::Image { .. }
    );
    if !leaf {
        let mut parts: Vec<Range<usize>> = i.marks.iter().filter(|m| !m.is_empty()).cloned().chain(i.children.iter().map(|c| c.range.clone()).filter(|r| !r.is_empty())).collect();
        check_tiles(note, &i.range, &mut parts, "inline")?;
    }
    Ok(())
}

fn check_block(b: &Block, outer: &Range<usize>, note: &str) -> Result<(), TestCaseError> {
    check_inside(&b.range, outer, note, "block")?;
    for m in &b.marks {
        check_inside(m, &b.range, note, "block mark")?;
    }
    let mut last = b.range.start;
    for c in &b.children {
        prop_assert!(c.range.start >= last, "block {:?} starts before its sibling ends at {} in {:?}", c.range, last, note);
        last = c.range.end;
        check_block(c, &b.range, note)?;
    }
    for i in &b.inlines {
        check_inside(&i.range, &b.range, note, "inline")?;
        check_inline(i, note)?;
    }
    if b.kind == BlockKind::Paragraph {
        let mut parts: Vec<Range<usize>> = b.inlines.iter().map(|i| i.range.clone()).filter(|r| !r.is_empty()).collect();
        check_tiles(note, &b.range, &mut parts, "paragraph")?;
    }
    Ok(())
}

fn check_note(note: &str) -> Result<(), TestCaseError> {
    let blocks = parse(note);
    let whole = 0..note.len();
    let mut last = 0;
    for b in &blocks {
        prop_assert!(b.range.start >= last, "block {:?} starts before its sibling ends at {} in {:?}", b.range, last, note);
        last = b.range.end;
        check_block(b, &whole, note)?;
    }
    Ok(())
}

#[test]
fn formatting_around_an_escaped_pipe_in_a_table_cell_fits_the_cell() {
    for note in [
        "planplan\u{1F389}**![[pic.png]]**\\| a | b |\n| --- | :-: |\n",
        "| **\\|** | c |\n| --- | --- |\n",
        "| ~~\\|~~ | c |\n| --- | --- |\n",
        "| *\\|* | c |\n| --- | --- |\n",
        "| \\|\\|**a** | c |\n| --- | --- |\n",
        "| a\\\\| c |\n| --- | --- |\n",
    ] {
        if let Err(err) = check_note(note) {
            panic!("{err}");
        }
    }
}

#[test]
fn a_link_label_holding_a_bracket_the_parser_kept_ends_where_its_text_ends() {
    for (note, label) in [("[``]`\\[[x]](y)", 1..10), ("[``]`\\[x](y)", 1..8), ("[``]`x](y)", 1..6), ("[``]`*b*](y)", 1..8), ("[``]`&amp;](y)", 1..10), ("[a [b] c](y)", 1..8)] {
        check_note(note).unwrap();
        let link = &parse(note)[0].inlines[0];
        assert!(matches!(&link.kind, InlineKind::Link { href, .. } if href == "y"), "{note}");
        assert_eq!(link.marks, [0..1, label.end..note.len()], "{note}");
        assert_eq!(link.children.first().map(|c| c.range.start), Some(label.start), "{note}");
        assert_eq!(link.children.last().map(|c| c.range.end), Some(label.end), "{note}");
    }
    check_note("![``]`x](y)").unwrap();
    assert!(matches!(&parse("![``]`x](y)")[0].inlines[0].kind, InlineKind::Image { alt, .. } if alt == "``]`x"));
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 3000, ..ProptestConfig::default() })]

    #[test]
    fn blocks_marks_and_drawn_text_fit_the_note_for_random_markdown(note in note()) {
        check_note(&note)?;
    }

    #[test]
    fn any_text_parses_without_a_panic_and_every_range_lies_on_character_boundaries(note in "\\PC{0,80}") {
        check_note(&note)?;
    }

    #[test]
    fn the_same_note_with_crlf_line_ends_parses_to_the_same_shape(note in note()) {
        let lf = note.replace("\r\n", "\n").replace('\r', "\n");
        let crlf = lf.replace('\n', "\r\n");
        check_note(&crlf)?;
        let kinds = |n: &str| {
            let mut out = Vec::new();
            for b in parse(n) {
                b.walk(&mut |b| out.push(format!("{:?}", b.kind)));
            }
            out
        };
        prop_assert_eq!(kinds(&lf).iter().map(|k| k.replace("\r", "")).collect::<Vec<_>>(), kinds(&crlf).iter().map(|k| k.replace("\r", "")).collect::<Vec<_>>());
    }
}

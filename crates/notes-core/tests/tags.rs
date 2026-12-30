use std::ops::Range;

use notes_core::markdown::{Block, Inline, InlineKind, Rgba, TagStyle, parse, parse_with_tags};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

fn inlines(note: &str) -> Vec<Inline> {
    parse_with_tags(note).remove(0).inlines
}

fn styles(note: &str) -> Vec<(TagStyle, String)> {
    let mut out = Vec::new();
    for block in &parse_with_tags(note) {
        block.walk(&mut |b| {
            for inline in &b.inlines {
                inline.walk(&mut |i| {
                    if let InlineKind::Tag { style } = &i.kind {
                        out.push((*style, note[i.marks[0].end..i.marks[1].start].to_owned()));
                    }
                });
            }
        });
    }
    out
}

fn colors(text: Option<[u8; 4]>, ground: Option<[u8; 4]>) -> TagStyle {
    let color = |c: [u8; 4]| Rgba { r: c[0], g: c[1], b: c[2], a: c[3] };
    TagStyle::Colors { text: text.map(color), ground: ground.map(color) }
}

#[test]
fn each_known_tag_becomes_one_pair_with_its_tags_as_marks() {
    for (name, style) in [
        ("u", TagStyle::Underline),
        ("mark", TagStyle::Highlight),
        ("sub", TagStyle::Subscript),
        ("sup", TagStyle::Superscript),
        ("kbd", TagStyle::Key),
        ("small", TagStyle::Small),
        ("b", TagStyle::Strong),
        ("strong", TagStyle::Strong),
        ("i", TagStyle::Emphasis),
        ("em", TagStyle::Emphasis),
        ("s", TagStyle::Strike),
        ("del", TagStyle::Strike),
    ] {
        let note = format!("a <{name}>b **c**</{name}> d");
        let list = inlines(&note);
        let tag = &list[1];
        assert_eq!(tag.kind, InlineKind::Tag { style }, "{note}");
        assert_eq!(tag.marks.iter().map(|m| &note[m.clone()]).collect::<Vec<_>>(), [format!("<{name}>"), format!("</{name}>")]);
        assert_eq!(tag.children.iter().map(|c| &note[c.range.clone()]).collect::<Vec<_>>(), ["b ", "**c**"]);
        assert_eq!(styles(&note.to_uppercase()), [(style, "B **C**".to_owned())], "capitals mean the same");
    }
}

#[test]
fn a_span_counts_only_with_colours_and_nothing_else() {
    let red = Some([255, 0, 0, 255]);
    for (style, want) in [
        ("color:red", colors(red, None)),
        (" COLOR : #F00 ; ", colors(red, None)),
        ("color:rgb(255, 0, 0)", colors(red, None)),
        ("color:hsl(0, 100%, 50%)", colors(red, None)),
        ("background-color:#ff000080", colors(None, Some([255, 0, 0, 128]))),
        ("color:blue;color:red;background-color:#fff", colors(red, Some([255; 4]))),
    ] {
        assert_eq!(styles(&format!("a <span style=\"{style}\">b</span>")), [(want, "b".to_owned())], "{style}");
    }
    assert_eq!(styles("a <span style='color:red'>b</span>").len(), 1);
    assert_eq!(styles("a <span style=color:red>b</span>").len(), 1);
}

#[test]
fn any_other_style_or_attribute_leaves_the_tags_as_source() {
    for open in [
        "<span>",
        "<span style=\"\">",
        "<span style=\"color:url(x.png)\">",
        "<span style=\"background-color:url(https://a.b/x.png)\">",
        "<span style=\"color:red;position:fixed\">",
        "<span style=\"position:absolute\">",
        "<span style=\"color:expression(alert(1))\">",
        "<span style=\"color:red;background:url(x)\">",
        "<span style=\"color:var(--x)\">",
        "<span style=\"color:red !important\">",
        "<span style=\"color\">",
        "<span style=\"color:red\" class=\"x\">",
        "<span class=\"x\" style=\"color:red\">",
        "<span onclick=\"x()\">",
        "<span/>",
    ] {
        let note = format!("a {open}b</span> c");
        assert_eq!(styles(&note), [], "{open}");
        assert_eq!(parse_with_tags(&note), parse(&note), "{open} stays as it was read");
    }
    for note in ["a <u class=\"x\">b</u>", "a <mark style=\"color:red\">b</mark>", "a <u id=x>b</u>", "a <font color=\"red\">b</font>", "a <u/>b</u>", "a <br class=\"x\">b"] {
        assert_eq!(parse_with_tags(note), parse(note), "{note}");
    }
}

#[test]
fn tags_that_do_not_pair_up_stay_as_source() {
    for note in [
        "a <u>b",
        "a b</u>",
        "a </u>b<u>",
        "one <u>two\n\nthree</u> four",
        "- a <u>b\n- c</u>",
        "a **<u>b** c</u>",
        "`<u>b</u>`",
        "```\n<u>b</u>\n```",
        "\\<u>b\\</u>",
        "    <u>b</u>",
    ] {
        assert_eq!(parse_with_tags(note), parse(note), "{note:?}");
    }
    assert_eq!(styles("<u>a <b>b</u> c</b>"), [(TagStyle::Underline, "a <b>b".to_owned())], "of two crossed pairs the one that closes first counts");
    assert_eq!(styles("<u>a <u class=\"x\">b</u> c</u>"), [(TagStyle::Underline, "a <u class=\"x\">b</u> c".to_owned())], "a tag left as source still uses up its own end");
    assert_eq!(styles("x <String> <u>a</u>"), [(TagStyle::Underline, "a".to_owned())]);
}

#[test]
fn a_line_break_tag_is_its_own_mark_in_every_spelling() {
    for tag in ["<br>", "<br/>", "<br />", "<BR>"] {
        let note = format!("a{tag}b");
        let list = inlines(&note);
        assert_eq!(list[1].kind, InlineKind::TagBreak, "{tag}");
        assert_eq!(list[1].marks, vec![1..1 + tag.len()]);
    }
}

#[test]
fn thousands_of_nested_or_open_tags_are_read_without_running_deep() {
    fn depth(list: &[Inline]) -> usize {
        list.iter().map(|i| 1 + depth(&i.children)).max().unwrap_or(0)
    }
    let nested = format!("x {}a{}", "<u>".repeat(5_000), "</u>".repeat(5_000));
    assert!(depth(&inlines(&nested)) <= 34);
    assert_eq!(styles(&format!("x {}<b>a</b>", "<u>".repeat(5_000))), [(TagStyle::Strong, "a".to_owned())]);
}

fn undone(list: &[Inline], out: &mut Vec<Inline>) {
    for inline in list {
        let mut children = Vec::new();
        undone(&inline.children, &mut children);
        match &inline.kind {
            InlineKind::Tag { .. } => {
                let mark = |r: &Range<usize>| Inline { kind: InlineKind::Html { html: String::new() }, range: r.clone(), marks: Vec::new(), children: Vec::new() };
                out.push(mark(&inline.marks[0]));
                out.extend(children);
                out.push(mark(&inline.marks[1]));
            }
            InlineKind::TagBreak | InlineKind::Html { .. } => {
                out.push(Inline { kind: InlineKind::Html { html: String::new() }, range: inline.range.clone(), marks: Vec::new(), children });
            }
            _ => out.push(Inline { children, ..inline.clone() }),
        }
    }
}

fn plain(blocks: &[Block]) -> Vec<Block> {
    let own = |b: &Block| {
        let mut inlines = Vec::new();
        undone(&b.inlines, &mut inlines);
        Block { inlines, children: plain(&b.children), ..b.clone() }
    };
    blocks.iter().map(own).collect()
}

const PIECES: [&str; 26] = [
    "word",
    " ",
    "\n",
    "\n\n",
    "**",
    "*",
    "`",
    "[a](b)",
    "[",
    "](c)",
    "- ",
    "| a | b |\n|---|---|\n",
    "<u>",
    "</u>",
    "<b>",
    "</b>",
    "<mark>",
    "</mark>",
    "<span style=\"color:red\">",
    "<span class=x>",
    "</span>",
    "<br>",
    "<kbd>K</kbd>",
    "é",
    "<!-- c -->",
    "$x$",
];

proptest! {
    #![proptest_config(Config { cases: 2000, rng_seed: RngSeed::Fixed(20261229), ..Config::default() })]
    #[test]
    fn pairing_only_groups_what_the_parser_read_and_every_pair_covers_its_text(parts in prop::collection::vec(0..PIECES.len(), 0..24)) {
        let note: String = parts.iter().map(|&i| PIECES[i]).collect();
        let paired = parse_with_tags(&note);
        prop_assert_eq!(plain(&paired), plain(&parse(&note)), "{:?}", note);
        let mut broken = None;
        for block in &paired {
            block.walk(&mut |b| {
                for inline in &b.inlines {
                    inline.walk(&mut |i| {
                        if let InlineKind::Tag { .. } = i.kind {
                            let ends: Vec<usize> = std::iter::once(i.marks[0].end).chain(i.children.iter().map(|c| c.range.end)).collect();
                            let starts: Vec<usize> = i.children.iter().map(|c| c.range.start).chain([i.marks[1].start]).collect();
                            if ends != starts || i.marks[0].start != i.range.start || i.marks[1].end != i.range.end {
                                broken = Some(i.clone());
                            }
                        }
                    });
                }
            });
        }
        prop_assert!(broken.is_none(), "{:?} in {:?}", broken, note);
    }
}

use std::ops::Range;

use notes_core::markdown::{Align, Block, BlockKind, Inline, InlineKind, parse};

fn texts<'a>(note: &'a str, ranges: &[Range<usize>]) -> Vec<&'a str> {
    ranges.iter().map(|r| &note[r.clone()]).collect()
}

fn blocks(note: &str) -> Vec<Block> {
    parse(note)
}

fn all_blocks(note: &str) -> Vec<Block> {
    let mut out = Vec::new();
    for b in parse(note) {
        b.walk(&mut |b| out.push(b.clone()));
    }
    out
}

fn all_inlines(note: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    for b in all_blocks(note) {
        for i in &b.inlines {
            i.walk(&mut |i| out.push(i.clone()));
        }
    }
    out
}

fn only_inline(note: &str) -> Inline {
    let b = blocks(note);
    assert_eq!(b.len(), 1, "{note:?} gives one block");
    assert_eq!(b[0].inlines.len(), 1, "{note:?} gives one inline: {:?}", b[0].inlines);
    b[0].inlines[0].clone()
}

fn text(t: &str) -> InlineKind {
    InlineKind::Text { text: t.to_owned() }
}

fn kinds(inlines: &[Inline]) -> Vec<InlineKind> {
    inlines.iter().map(|i| i.kind.clone()).collect()
}

fn images(note: &str) -> Vec<(String, String, Option<String>)> {
    all_inlines(note)
        .into_iter()
        .filter_map(|i| match i.kind {
            InlineKind::Image { src, alt, written, .. } => Some((src, alt, written)),
            _ => None,
        })
        .collect()
}

fn spaced(src: &str, alt: &str, written: &str) -> (String, String, Option<String>) {
    (src.to_owned(), alt.to_owned(), Some(written.to_owned()))
}

#[test]
fn atx_headings_one_to_six_keep_their_hashes_and_closing_sequence_as_marks() {
    for level in 1..=6u8 {
        let note = format!("{} Title ##", "#".repeat(level as usize));
        let b = blocks(&note);
        assert_eq!(b[0].kind, BlockKind::Heading { level });
        assert_eq!(texts(&note, &b[0].marks), [format!("{} ", "#".repeat(level as usize)).as_str(), " ##"]);
        assert_eq!(kinds(&b[0].inlines), [text("Title")]);
    }
    assert_eq!(blocks("####### seven")[0].kind, BlockKind::Paragraph);
    assert_eq!(blocks("#no space")[0].kind, BlockKind::Paragraph);
}

#[test]
fn a_setext_heading_marks_its_underline() {
    let note = "Title\n===";
    let b = blocks(note);
    assert_eq!(b[0].kind, BlockKind::Heading { level: 1 });
    assert_eq!(texts(note, &b[0].marks), ["\n==="]);
    assert_eq!(blocks("Sub\n---")[0].kind, BlockKind::Heading { level: 2 });
}

#[test]
fn emphasis_strong_and_strikethrough_mark_their_delimiters() {
    for (note, kind, open) in [
        ("*a*", InlineKind::Emphasis, "*"),
        ("_a_", InlineKind::Emphasis, "_"),
        ("**a**", InlineKind::Strong, "**"),
        ("__a__", InlineKind::Strong, "__"),
        ("~~a~~", InlineKind::Strike, "~~"),
    ] {
        let i = only_inline(note);
        assert_eq!(i.kind, kind, "{note}");
        assert_eq!(texts(note, &i.marks), [open, open], "{note}");
        assert_eq!(kinds(&i.children), [text("a")], "{note}");
    }
    assert_eq!(kinds(&blocks("~a~")[0].inlines), [text("~a~")]);
}

#[test]
fn code_spans_mark_their_backtick_runs_and_keep_the_code_as_written() {
    let i = only_inline("`a`");
    assert_eq!(i.kind, InlineKind::Code { code: "a".to_owned() });
    assert_eq!(texts("`a`", &i.marks), ["`", "`"]);
    let note = "``a ` b``";
    let i = only_inline(note);
    assert_eq!(i.kind, InlineKind::Code { code: "a ` b".to_owned() });
    assert_eq!(texts(note, &i.marks), ["``", "``"]);
}

#[test]
fn a_fenced_block_marks_both_fence_lines_with_the_info_string_and_an_indented_block_has_no_marks() {
    let note = "```js title\nlet a;\n```";
    let b = blocks(note);
    assert_eq!(b[0].kind, BlockKind::CodeFence { info: "js title".to_owned(), code: "let a;\n".to_owned() });
    assert_eq!(texts(note, &b[0].marks), ["```js title", "```"]);
    let open = "~~~\nstill code";
    let b = blocks(open);
    assert_eq!(texts(open, &b[0].marks), ["~~~"]);
    assert_eq!(b[0].range, 0..open.len());
    let b = blocks("    code\n    more");
    assert_eq!(b[0].kind, BlockKind::IndentedCode { code: "code\nmore\n".to_owned() });
    assert!(b[0].marks.is_empty());
}

#[test]
fn a_quote_marks_each_marker_with_its_space_and_nests() {
    let note = "> a\n> b\nlazy";
    let b = blocks(note);
    assert_eq!(b[0].kind, BlockKind::Quote);
    assert_eq!(texts(note, &b[0].marks), ["> ", "> "]);
    let note = "> > inner\n> outer";
    let outer = &blocks(note)[0];
    assert_eq!(texts(note, &outer.marks), ["> ", "> "]);
    assert_eq!(outer.children[0].kind, BlockKind::Quote);
    assert_eq!(texts(note, &outer.children[0].marks), ["> "]);
}

#[test]
fn nested_lists_mark_each_marker_and_know_whether_they_are_tight() {
    let note = "- a\n  - b\n\n1. x\n\n2. y";
    let b = blocks(note);
    assert_eq!(b[0].kind, BlockKind::BulletList { tight: true });
    let item = &b[0].children[0];
    assert_eq!(texts(note, &item.marks), ["- "]);
    assert_eq!(item.children[0].kind, BlockKind::Paragraph);
    assert_eq!(item.children[1].kind, BlockKind::BulletList { tight: true });
    assert_eq!(texts(note, &item.children[1].children[0].marks), ["- "]);
    assert_eq!(b[1].kind, BlockKind::OrderedList { start: 1, tight: false });
    assert_eq!(texts(note, &b[1].children[1].marks), ["2. "]);
    assert_eq!(blocks("3) c")[0].kind, BlockKind::OrderedList { start: 3, tight: true });
}

#[test]
fn task_items_mark_their_box_and_read_x_in_either_case() {
    let note = "- [ ] open\n- [x] done\n- [X] also";
    let items = &blocks(note)[0].children;
    let tasks: Vec<_> = items.iter().map(|i| i.kind.clone()).collect();
    assert_eq!(tasks, [BlockKind::ListItem { task: Some(false) }, BlockKind::ListItem { task: Some(true) }, BlockKind::ListItem { task: Some(true) }]);
    assert_eq!(texts(note, &items[0].marks), ["- ", "[ ]"]);
    assert_eq!(kinds(&items[0].children[0].inlines), [text(" open")]);
    assert_eq!(blocks("- [ ]")[0].children[0].kind, BlockKind::ListItem { task: None });
    assert_eq!(blocks("- [x]done")[0].children[0].kind, BlockKind::ListItem { task: None });
    assert_eq!(blocks("- # [ ] heading")[0].children[0].kind, BlockKind::ListItem { task: None });
}

#[test]
fn a_table_marks_its_pipes_and_delimiter_row_and_reads_each_alignment() {
    let note = "| L | R | C | N |\n| :-- | --: | :-: | --- |\n| a | b \\| c | d | e |";
    let t = &blocks(note)[0];
    assert_eq!(t.kind, BlockKind::Table);
    assert_eq!(texts(note, &t.marks), ["| :-- | --: | :-: | --- |"]);
    let head = &t.children[0];
    assert_eq!(head.kind, BlockKind::TableHead);
    let aligns: Vec<_> = head.children[0].children.iter().map(|c| c.kind.clone()).collect();
    assert_eq!(
        aligns,
        [
            BlockKind::TableCell { header: true, align: Align::Left },
            BlockKind::TableCell { header: true, align: Align::Right },
            BlockKind::TableCell { header: true, align: Align::Center },
            BlockKind::TableCell { header: true, align: Align::None },
        ]
    );
    let row = &t.children[1].children[0];
    assert_eq!(texts(note, &row.marks), ["|", "|", "|", "|", "|"]);
    assert_eq!(kinds(&row.children[1].inlines), [text("b | c")]);
}

#[test]
fn text_before_an_escaped_pipe_in_a_cell_ends_where_it_ends_in_the_note() {
    let note = "| **x**\\| a | b |\n| --- | --- |\n";
    let cell = &blocks(note)[0].children[0].children[0].children[0];
    let strong = &cell.inlines[0];
    assert_eq!(strong.kind, InlineKind::Strong);
    assert_eq!(&note[strong.range.clone()], "**x**");
    assert_eq!(texts(note, &strong.marks), ["**", "**"]);
    assert_eq!(&note[strong.children[0].range.clone()], "x");
    assert_eq!(&note[cell.inlines[1].range.clone()], "\\| a", "the escape starts the text it escapes");
    let note = "| **x**\\a | b |\n| --- | --- |\n";
    let cell = &blocks(note)[0].children[0].children[0].children[0];
    assert_eq!(&note[cell.inlines[0].range.clone()], "**x**", "a backslash before anything else changes nothing");
    assert_eq!(&note[cell.inlines[1].range.clone()], "\\a");
}

#[test]
fn bold_around_an_escaped_pipe_in_a_cell_marks_its_own_stars() {
    let note = "| **\\|** | c |\n| --- | --- |\n";
    let strong = &blocks(note)[0].children[0].children[0].children[0].inlines[0];
    assert_eq!(strong.kind, InlineKind::Strong);
    assert_eq!(&note[strong.range.clone()], "**\\|**");
    assert_eq!(texts(note, &strong.marks), ["**", "**"]);
    assert_eq!(&note[strong.children[0].range.clone()], "\\|");
}

#[test]
fn a_spaced_picture_with_an_escaped_pipe_in_its_alt_text_marks_its_destination() {
    let note = "| ![a\\|b](my pic.png) | c |\n| --- | --- |\n";
    let image = &blocks(note)[0].children[0].children[0].children[0].inlines[0];
    assert_eq!(texts(note, &image.marks), ["![", "](my pic.png)"]);
    let note = "![a b](my pic.png)";
    let image = &blocks(note)[0].inlines[0];
    assert_eq!(texts(note, &image.marks), ["![", "](my pic.png)"], "outside a table nothing moves");
}

#[test]
fn links_mark_the_brackets_and_the_destination_and_keep_href_and_title() {
    let note = "[a *b*](u \"t\")";
    let i = only_inline(note);
    assert_eq!(i.kind, InlineKind::Link { href: "u".to_owned(), title: Some("t".to_owned()) });
    assert_eq!(texts(note, &i.marks), ["[", "](u \"t\")"]);
    assert_eq!(kinds(&i.children)[0], text("a "));
    let note = "[x]\n\n[x]: /there";
    let i = &blocks(note)[0].inlines[0];
    assert_eq!(i.kind, InlineKind::Link { href: "/there".to_owned(), title: None });
    assert_eq!(texts(note, &i.marks), ["[", "]"]);
    let note = "<https://x.y/z>";
    let i = only_inline(note);
    assert_eq!(texts(note, &i.marks), ["<", ">"]);
    assert_eq!(kinds(&i.children), [text("https://x.y/z")]);
}

#[test]
fn pictures_and_spaced_picture_paths_keep_alt_source_and_the_written_path() {
    let note = "![alt](p.png)";
    let i = only_inline(note);
    assert_eq!(i.kind, InlineKind::Image { src: "p.png".to_owned(), title: None, alt: "alt".to_owned(), written: None });
    assert_eq!(texts(note, &i.marks), ["![", "](p.png)"]);
    let note = "![a b](my pic.png)";
    let i = only_inline(note);
    assert_eq!(i.kind, InlineKind::Image { src: "my%20pic.png".to_owned(), title: None, alt: "a b".to_owned(), written: Some("my pic.png".to_owned()) });
    assert_eq!(texts(note, &i.marks), ["![", "](my pic.png)"]);
}

#[test]
fn wikilinks_keep_the_raw_text_with_a_label_and_an_embed_marks_its_bang() {
    let note = "[[Note|Label]]";
    let i = only_inline(note);
    assert_eq!(i.kind, InlineKind::WikiLink { raw: "Note|Label".to_owned(), embed: false });
    assert_eq!(texts(note, &i.marks), ["[[", "]]"]);
    let note = "![[pic one.png]]";
    let i = only_inline(note);
    assert_eq!(i.kind, InlineKind::WikiLink { raw: "pic one.png".to_owned(), embed: true });
    assert_eq!(texts(note, &i.marks), ["![[", "]]"]);
}

#[test]
fn a_wikilink_followed_by_a_paren_or_inside_a_link_is_not_a_wikilink() {
    assert!(!all_inlines("[[x]](y)").iter().any(|i| matches!(i.kind, InlineKind::WikiLink { .. })));
    let inside = all_inlines("[see [[Inner]] here](u)");
    assert!(inside.iter().any(|i| matches!(i.kind, InlineKind::Link { .. })));
    assert!(!inside.iter().any(|i| matches!(i.kind, InlineKind::WikiLink { .. })));
    assert_eq!(kinds(&blocks("[[]]")[0].inlines), [text("[[]]")]);
}

#[test]
fn inline_and_display_math_mark_their_dollars_and_a_math_block_marks_both_fences() {
    let i = only_inline("$x^2$");
    assert_eq!(i.kind, InlineKind::Math { latex: "x^2".to_owned(), display: false });
    assert_eq!(texts("$x^2$", &i.marks), ["$", "$"]);
    let b = &blocks("$$x$$ b")[0];
    assert_eq!(b.inlines[0].kind, InlineKind::Math { latex: "x".to_owned(), display: true });
    assert_eq!(texts("$$x$$ b", &b.inlines[0].marks), ["$$", "$$"]);
    let note = "$$\nx\n$$";
    let b = &blocks(note)[0];
    assert_eq!(b.kind, BlockKind::MathBlock { latex: "\nx\n".to_owned() });
    assert_eq!(texts(note, &b.marks), ["$$", "$$"]);
}

#[test]
fn an_escaped_dollar_marks_its_backslash() {
    let note = "\\$5";
    let b = &blocks(note)[0];
    assert_eq!(kinds(&b.inlines), [InlineKind::EscapedDollar, text("5")]);
    assert_eq!(texts(note, &b.inlines[0].marks), ["\\"]);
}

#[test]
fn other_backslash_escapes_mark_their_backslash_inside_the_text() {
    let note = "\\*not em\\*";
    let i = only_inline(note);
    assert_eq!(i.kind, text("*not em*"));
    assert_eq!(texts(note, &i.marks), ["\\", "\\"]);
    assert_eq!(kinds(&blocks("a\\ b")[0].inlines), [text("a\\ b")]);
}

#[test]
fn raw_html_is_kept_inline_and_as_a_block() {
    let b = &blocks("a <b>x</b>")[0];
    assert_eq!(kinds(&b.inlines), [text("a "), InlineKind::Html { html: "<b>".to_owned() }, text("x"), InlineKind::Html { html: "</b>".to_owned() }]);
    assert_eq!(blocks("<div>\nhi\n</div>")[0].kind, BlockKind::Html { html: "<div>\nhi\n</div>".to_owned() });
}

#[test]
fn hard_breaks_from_a_backslash_or_two_spaces_and_only_the_backslash_is_a_mark() {
    let note = "a\\\nb";
    let b = &blocks(note)[0];
    assert_eq!(kinds(&b.inlines), [text("a"), InlineKind::HardBreak, text("b")]);
    assert_eq!(texts(note, &b.inlines[1].marks), ["\\"]);
    let note = "a  \nb";
    let b = &blocks(note)[0];
    assert_eq!(kinds(&b.inlines), [text("a"), InlineKind::HardBreak, text("b")]);
    assert!(b.inlines[1].marks.is_empty());
    assert_eq!(kinds(&blocks("a\nb")[0].inlines), [text("a"), InlineKind::SoftBreak, text("b")]);
}

#[test]
fn front_matter_is_never_parsed_and_ranges_count_from_the_start_of_the_note() {
    let note = "---\ntitle: x\n---\n# After";
    let b = blocks(note);
    assert_eq!(b.len(), 1);
    assert_eq!(b[0].kind, BlockKind::Heading { level: 1 });
    assert_eq!(&note[b[0].range.clone()], "# After");
}

#[test]
fn crlf_text_gives_ranges_in_the_note_as_written() {
    let note = "# H\r\n\r\nline one\r\nline two";
    let b = blocks(note);
    assert_eq!(&note[b[0].range.clone()], "# H");
    assert_eq!(&note[b[1].range.clone()], "line one\r\nline two");
    assert_eq!(kinds(&b[1].inlines), [text("line one"), InlineKind::SoftBreak, text("line two")]);
    assert_eq!(&note[b[1].inlines[2].range.clone()], "line two");
}

#[test]
fn a_nul_reads_as_the_replacement_character_and_ranges_stay_in_the_note() {
    let note = "a\u{0}b";
    let i = only_inline(note);
    assert_eq!(i.kind, text("a\u{FFFD}b"));
    assert_eq!(i.range, 0..note.len());
}

#[test]
fn a_note_of_marks_only_and_an_unclosed_fence_parse_without_a_panic() {
    assert_eq!(kinds(&blocks("**")[0].inlines), [text("**")]);
    assert_eq!(kinds(&blocks("[[]]")[0].inlines), [text("[[]]")]);
    assert_eq!(kinds(&blocks("$$")[0].inlines), [text("$$")]);
    assert_eq!(blocks("```")[0].kind, BlockKind::CodeFence { info: String::new(), code: String::new() });
    assert!(blocks("").is_empty());
    assert!(blocks("   ").is_empty());
}

#[test]
fn math_the_parser_turns_inline_math_into_one_token_before_emphasis_and_escapes() {
    assert_eq!(kinds(&blocks("$a_1 * b_2$")[0].inlines), [InlineKind::Math { latex: "a_1 * b_2".to_owned(), display: false }]);
    let math = |l: &str| InlineKind::Math { latex: l.to_owned(), display: false };
    assert_eq!(kinds(&blocks("two $a$ and $b$ here")[0].inlines), [text("two "), math("a"), text(" and "), math("b"), text(" here")]);
    let em = only_inline("*$x_1$*");
    assert_eq!(em.kind, InlineKind::Emphasis);
    assert_eq!(kinds(&em.children), [math("x_1")]);
}

#[test]
fn math_prices_stay_text() {
    for note in ["costs $5 and $10", "$20,000 and $30,000", "unclosed $x"] {
        assert_eq!(kinds(&blocks(note)[0].inlines), [text(note)], "{note}");
    }
}

#[test]
fn math_an_escaped_dollar_is_its_own_token_and_never_opens_math() {
    assert_eq!(kinds(&blocks("\\$5")[0].inlines), [InlineKind::EscapedDollar, text("5")]);
    assert_eq!(kinds(&blocks("\\$a\\$")[0].inlines), [InlineKind::EscapedDollar, text("a"), InlineKind::EscapedDollar]);
    assert_eq!(kinds(&blocks("\\\\$a$")[0].inlines), [text("\\"), InlineKind::Math { latex: "a".to_owned(), display: false }]);
}

#[test]
fn math_code_keeps_its_dollars() {
    assert_eq!(kinds(&blocks("`$not math$`")[0].inlines), [InlineKind::Code { code: "$not math$".to_owned() }]);
    assert_eq!(blocks("```\n$x$\n```")[0].kind, BlockKind::CodeFence { info: String::new(), code: "$x$\n".to_owned() });
    assert_eq!(blocks("    $x$")[0].kind, BlockKind::IndentedCode { code: "$x$\n".to_owned() });
}

#[test]
fn math_a_display_block_on_its_own_lines_is_a_block_token() {
    let latex = |note: &str| match &blocks(note)[0].kind {
        BlockKind::MathBlock { latex } => latex.clone(),
        other => panic!("{note:?} gives {other:?}"),
    };
    assert_eq!(latex("$$\n\\int_0^1 x\\,dx\n$$"), "\n\\int_0^1 x\\,dx\n");
    assert_eq!(latex("$$x^2$$"), "x^2");
    assert_eq!(latex("$$x^2$$   "), "x^2");
    assert_eq!(latex("  $$\n  x\n  $$"), "\n  x\n  ");
}

#[test]
fn math_a_display_block_ends_at_its_first_closing_pair() {
    let display = |l: &str| InlineKind::Math { latex: l.to_owned(), display: true };
    assert_eq!(kinds(&blocks("$$a$$ and more")[0].inlines), [display("a"), text(" and more")]);
    assert_eq!(kinds(&blocks("$$\na\n$$ more")[0].inlines), [display("\na\n"), text(" more")]);
}

#[test]
fn math_a_blank_line_or_the_end_of_the_note_leaves_the_dollars_as_text() {
    let b = blocks("$$\n\nx\n$$");
    assert_eq!(kinds(&b[0].inlines), [text("$$")]);
    assert_eq!(kinds(&b[1].inlines), [text("x"), InlineKind::SoftBreak, text("$$")]);
    assert_eq!(kinds(&blocks("$$\nx")[0].inlines), [text("$$"), InlineKind::SoftBreak, text("x")]);
}

#[test]
fn math_display_math_inside_a_paragraph_is_inline_display_math() {
    assert_eq!(kinds(&blocks("text\n$$\nx\n$$")[0].inlines), [text("text"), InlineKind::SoftBreak, InlineKind::Math { latex: "\nx\n".to_owned(), display: true }]);
}

#[test]
fn math_blocks_work_inside_lists_and_quotes() {
    let item = &blocks("- item\n\n  $$\n  y\n  $$")[0].children[0];
    assert_eq!(item.children[1].kind, BlockKind::MathBlock { latex: "\ny\n".to_owned() });
    let quote = &blocks("> $$\n> q\n> $$")[0];
    assert_eq!(quote.children[0].kind, BlockKind::MathBlock { latex: "\nq\n".to_owned() });
}

#[test]
fn math_in_a_table_cell() {
    let cells: Vec<Block> = all_blocks("| a | b |\n|---|---|\n| $x^2$ | y |").into_iter().filter(|b| matches!(b.kind, BlockKind::TableCell { header: false, .. })).collect();
    assert_eq!(kinds(&cells[0].inlines), [InlineKind::Math { latex: "x^2".to_owned(), display: false }]);
}

#[test]
fn spaced_an_image_path_with_spaces_as_obsidian_writes_it_is_a_picture_with_the_path_kept_as_written() {
    assert_eq!(
        images("![](Jide-1 screenshots/jide1-phone-03-feed-playing-late.png)"),
        [spaced("Jide-1%20screenshots/jide1-phone-03-feed-playing-late.png", "", "Jide-1 screenshots/jide1-phone-03-feed-playing-late.png")]
    );
}

#[test]
fn spaced_image_paths_keep_their_alt_text_any_case_of_extension_and_several_on_a_line() {
    assert_eq!(
        images("Before ![Feed cards](my shots/one.PNG) and ![](my shots/two.jpeg) after."),
        [spaced("my%20shots/one.PNG", "Feed cards", "my shots/one.PNG"), spaced("my%20shots/two.jpeg", "", "my shots/two.jpeg")]
    );
}

#[test]
fn spaced_a_path_without_spaces_still_goes_through_the_standard_rule_unchanged() {
    assert_eq!(images("![x](shots/one.png)"), [("shots/one.png".to_owned(), "x".to_owned(), None)]);
    assert_eq!(images("![x](<my shots/one.png>)"), [("my%20shots/one.png".to_owned(), "x".to_owned(), None)]);
}

#[test]
fn spaced_paths_that_are_not_pictures_or_that_are_not_safe_stay_text() {
    for note in [
        "![](my notes/plan.md)",
        "![](my shots/one.png \"A title\")",
        "![]( my shots/one.png)",
        "![](my shots/one.png )",
        "![](javascript:alert me.png)",
        "![](my shots/one)",
        "![](my shots/one.png",
        "[](my shots/one.png)",
    ] {
        assert!(images(note).is_empty(), "{note}");
    }
}

#[test]
fn spaced_a_spaced_image_path_works_inside_a_table_cell_and_a_list_item() {
    assert_eq!(images("| Shot |\n| --- |\n| ![](my shots/one.png) |\n")[0].2.as_deref(), Some("my shots/one.png"));
    assert_eq!(images("- ![](my shots/one.png)\n")[0].2.as_deref(), Some("my shots/one.png"));
}

#[test]
fn spaced_the_rule_stops_at_the_end_of_a_link_label_so_reference_links_round_it_survive() {
    let inlines = all_inlines("[![](a b][r].png)\n\n[r]: /u\n");
    assert!(inlines.iter().any(|i| i.kind == InlineKind::Link { href: "/u".to_owned(), title: None }));
    assert!(!inlines.iter().any(|i| matches!(i.kind, InlineKind::Image { .. })));
    assert_eq!(images("[a ![](x y.png)](u)").into_iter().map(|i| i.2).collect::<Vec<_>>(), [Some("x y.png".to_owned())]);
}

#[test]
fn spaced_parentheses_in_a_spaced_path_bare_or_escaped_read_as_the_same_picture() {
    assert_eq!(images("![](a (1) b.png)"), [spaced("a%20(1)%20b.png", "", "a (1) b.png")]);
    assert_eq!(images("![](a \\(1\\) b.png)"), [spaced("a%20(1)%20b.png", "", "a (1) b.png")]);
    assert_eq!(images("![](a b.png) and (c d.png)").into_iter().map(|i| i.2).collect::<Vec<_>>(), [Some("a b.png".to_owned())]);
    assert!(images("![](a (b.png)").is_empty());
}

#[test]
fn spaced_an_escaped_alt_as_the_editor_writes_it_back_still_reads_as_a_picture_with_the_alt_the_standard_rule_gives() {
    let standard = images("![a \\[1\\] \\*b\\*](x.png)");
    let with_space = images("![a \\[1\\] \\*b\\*](x y.png)");
    assert_eq!(with_space[0].1, standard[0].1);
    assert_eq!(with_space[0].2.as_deref(), Some("x y.png"));
    assert_eq!(images("![a [1]](x y.png)").into_iter().map(|i| (i.1, i.2)).collect::<Vec<_>>(), [("a [1]".to_owned(), Some("x y.png".to_owned()))]);
    assert!(images("![a [1](x y.png)").is_empty());
    assert!(images("![](x [1] y.png)").is_empty());
}

#[test]
fn spaced_a_data_uri_with_a_space_is_not_a_spaced_picture_and_crlf_text_parses_the_same() {
    assert!(images("![](data:image/png;base64,AA A.png)").is_empty());
    assert_eq!(images("Shots:\r\n\r\n![](a b.png)\r\n").into_iter().map(|i| i.2).collect::<Vec<_>>(), [Some("a b.png".to_owned())]);
}

#[test]
fn spaced_is_spaced_image_path_needs_a_space_no_edge_spaces_and_a_picture_extension() {
    use notes_core::markdown::is_spaced_image_path;
    assert!(is_spaced_image_path("a b.png"));
    assert!(is_spaced_image_path("a b.avif"));
    assert!(!is_spaced_image_path("ab.png"));
    assert!(!is_spaced_image_path(" a b.png"));
    assert!(!is_spaced_image_path("a b.png "));
    assert!(!is_spaced_image_path("a b.md"));
    assert!(!is_spaced_image_path("a b.png \"title\""));
}

#[test]
fn spaced_emphasis_flush_against_a_letter_is_not_emphasis_when_an_emoji_sits_inside_its_edge() {
    assert_eq!(kinds(&blocks("**🔥**Hot")[0].inlines), [text("**🔥**Hot")]);
    assert_eq!(kinds(&blocks("**🔥** hot")[0].inlines)[0], InlineKind::Strong);
    assert_eq!(kinds(&blocks("**(x)**y")[0].inlines), [text("**(x)**y")]);
}

#[test]
fn a_picture_whose_destination_does_not_parse_is_not_read_through_its_label_as_markdown_it_does() {
    let note = "[x]: /ref\n\n![x](two  spaces.gif \"t\")";
    let inlines = &blocks(note)[0].inlines;
    assert_eq!(inlines[0].kind, text("!"));
    assert_eq!(inlines[1].kind, InlineKind::Link { href: "/ref".to_owned(), title: None });
    assert!(images("[x]: /ref\n\n![x][] and ![x]").len() == 2);
}

#[test]
fn a_backslash_before_spaces_stays_text_and_the_spaces_still_make_a_hard_break() {
    let b = &blocks("\\  \nnext")[0];
    assert_eq!(kinds(&b.inlines), [text("\\"), InlineKind::HardBreak, text("next")]);
}

#[test]
fn a_tab_after_a_quote_marker_keeps_the_ranges_on_the_right_characters() {
    let note = ">\t*a* \\*";
    let p = &blocks(note)[0].children[0];
    assert_eq!(&note[p.inlines[0].range.clone()], "*a*");
    let escaped = &p.inlines[1];
    assert_eq!(texts(note, &escaped.marks), ["\\"]);
}

#[test]
fn a_math_block_ends_a_quote_and_a_table_but_cannot_break_into_a_paragraph() {
    let b = blocks("> q\n$$\nx\n$$");
    assert_eq!(b[0].kind, BlockKind::Quote);
    assert_eq!(b[1].kind, BlockKind::MathBlock { latex: "\nx\n".to_owned() });
    let b = blocks("| a |\n| - |\n$$\nx\n$$");
    assert_eq!(b[0].kind, BlockKind::Table);
    assert_eq!(b[1].kind, BlockKind::MathBlock { latex: "\nx\n".to_owned() });
    assert_eq!(blocks("p\n$$\nx\n$$").len(), 1);
}

#[test]
fn a_list_item_of_any_number_ends_a_quote_but_only_one_starting_at_one_breaks_into_a_paragraph() {
    let b = blocks("> q\n3) item");
    assert_eq!(b.len(), 2);
    assert_eq!(b[1].kind, BlockKind::OrderedList { start: 3, tight: true });
    assert_eq!(blocks("p\n3) item").len(), 1);
    assert_eq!(blocks("p\n1) item").len(), 2);
}

#[test]
fn a_table_breaks_into_a_paragraph_but_not_into_a_quote_and_needs_a_pipe_in_its_header() {
    assert_eq!(blocks("p\n| a |\n| - |")[1].kind, BlockKind::Table);
    let b = blocks("> q\n| a |\n| - |");
    assert_eq!(b.len(), 1);
    assert_eq!(b[0].children.len(), 1);
    assert_eq!(blocks("a\n-|-")[0].kind, BlockKind::Paragraph);
    assert_eq!(blocks("- x\n\t-\t|")[0].kind, BlockKind::BulletList { tight: true });
}

#[test]
fn parsing_the_same_note_twice_gives_the_same_tree() {
    let note = "# T\n\n- [ ] a **b** $c$\n\n| x |\n| - |\n| [[y]] |";
    assert_eq!(parse(note), parse(note));
}

#[test]
fn markdown_it_keeps_empty_text_tokens_that_draw_nothing_where_ours_has_none() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!("fixtures/markdown.json")).expect("fixture");
    let case = fixture["cases"].as_array().expect("cases").iter().find(|c| c["text"] == "# Plan **now**").expect("the heading case");
    let theirs = case["blocks"][1]["i"].as_array().expect("inline").clone();
    assert_eq!(theirs.last(), Some(&serde_json::json!(["text", ""])));
    assert_eq!(kinds(&blocks("# Plan **now**")[0].inlines), [text("Plan "), InlineKind::Strong]);
}

#[test]
fn a_tight_list_item_holds_a_paragraph_block_where_markdown_it_hides_its_paragraph() {
    let item = &blocks("- a\n- b")[0].children[0];
    assert_eq!(item.children[0].kind, BlockKind::Paragraph);
    assert_eq!(blocks("- a\n- b")[0].kind, BlockKind::BulletList { tight: true });
}

#[test]
fn our_list_ranges_stop_at_their_content_where_markdown_it_line_maps_run_through_trailing_blank_lines() {
    let note = "- a\n\n\nnext";
    let list = &blocks(note)[0];
    assert_eq!(&note[list.range.clone()], "- a");
}

#[test]
fn inside_a_quote_a_lazy_line_loses_its_indentation_where_notes_app_keeps_it() {
    let code = all_inlines("> a\n  `x\n  y`").into_iter().find_map(|i| match i.kind {
        InlineKind::Code { code } => Some(code),
        _ => None,
    });
    assert_eq!(
        code.as_deref(),
        Some("x y"),
        "notes-app reads x   y here: the crate drops the indentation of a lazy line, and only spaces inside a span that crosses such a line differ"
    );
}

#[test]
fn emphasis_across_an_indented_line_keeps_its_range_on_the_delimiters() {
    let note = "- ~~a\n    b~~";
    let strike = &blocks(note)[0].children[0].children[0].inlines[0];
    assert_eq!(strike.kind, InlineKind::Strike);
    assert_eq!(&note[strike.range.clone()], "~~a\n    b~~");
    assert_eq!(texts(note, &strike.marks), ["~~", "~~"]);
}

#[test]
fn an_unclosed_fence_in_a_quote_stays_inside_the_quote_and_in_a_list_item_takes_the_blank_lines_after_it() {
    let note = ">```\n";
    let quote = &blocks(note)[0];
    assert!(quote.children[0].range.end <= quote.range.end);
    let note = "- ```\n\n\n# next";
    let b = blocks(note);
    let fence = &b[0].children[0].children[0];
    assert_eq!(fence.kind, BlockKind::CodeFence { info: String::new(), code: "\n\n".to_owned() });
    assert_eq!(&note[fence.range.clone()], "```\n\n\n");
    assert_eq!(b[1].kind, BlockKind::Heading { level: 1 });
    let note = "- ```\n\u{a0}";
    let b = blocks(note);
    assert_eq!(b.len(), 2, "a no-break space is not a blank line");
    assert!(b[0].range.end <= b[1].range.start);
}

use notes_core::clipboard_html::windows_clipboard_html;
use notes_core::html_markdown::{Converted, MAX_HTML_BYTES, html_to_markdown};
use notes_core::markdown::{Align, Block, BlockKind, Inline, InlineKind, parse};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

fn converted(html: &str) -> Converted {
    html_to_markdown(html).unwrap_or_else(|| panic!("{} bytes were refused", html.len()))
}

fn md(html: &str) -> String {
    converted(html).markdown
}

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("fixtures/clipboard/", $name))
    };
}

#[test]
fn a_page_copied_from_chrome_keeps_its_structure() {
    let wanted = "## Watering the *greenhouse*

Check the\u{a0}[soil guide](https://example.com/guide_(2026)?q=a&b=c)\u{a0}first. Use\u{a0}`snake_case`\u{a0}names, version 1.5 and\u{a0}**never**\u{a0}water at noon.

- Tomatoes
  - Cherry
  - Roma
- Beans 🌱

Café at 5\u{a0}pm\\
Bring \\<gloves>";
    assert_eq!(converted(fixture!("chrome.html")), Converted { markdown: wanted.to_owned(), says_more_than_text: true, one_paragraph: false, starts_with_list: false });
}

#[test]
fn word_paragraphs_with_list_styles_become_lists() {
    let wanted = "# Garden plan

The **beds** need work, says [the plan](https://example.com/plan).

- Dig
  - North *bed*
- Plant

1. Order seeds
2. Pay the bill

| Bed | Crop |
| --- | --- |
| North | Beans<br>Peas \\| mint |";
    assert_eq!(md(fixture!("word.html")), wanted);
}

#[test]
fn word_levels_without_end_are_held_in() {
    let html: String = (0..5000).map(|i| format!("<p style='mso-list:l0 level{i} lfo1'>x</p>")).collect();
    assert_eq!(md(&html).matches('x').count(), 5000);
}

#[test]
fn the_bold_wrapper_of_google_docs_is_not_bold() {
    let wanted = "## Budget

Spend **less** *every* month, see [the sheet](https://example.com/sheet)~~old~~

- Rent
  - Paid on the 1st
- Food";
    assert_eq!(md(fixture!("google-docs.html")), wanted);
}

#[test]
fn cells_copied_from_excel_become_a_table() {
    let wanted = "| Item | Cost | Note |
| --- | ---: | --- |
| Seeds | 12.50 |  |
| Total * |  | a_b |";
    assert_eq!(md(fixture!("excel.html")), wanted);
}

#[test]
fn lines_copied_from_vs_code_become_a_code_block() {
    let wanted = "```
fn main() {
    println!(\"a < b\");

    2 * 3 * 4;
}
```";
    assert_eq!(md(fixture!("vs-code.html")), wanted);
}

#[test]
fn one_word_copied_from_vs_code_says_no_more_than_its_text() {
    let html = r#"<div style="font-family: Consolas, 'Courier New', monospace;white-space: pre;"><div><span style="color: #569cd6;">notes</span></div></div>"#;
    let found = converted(html);
    assert_eq!((found.markdown.as_str(), found.says_more_than_text), ("notes", false));
}

#[test]
fn plain_paragraphs_say_no_more_than_their_text() {
    for html in ["", "one", "<p>one</p><p>two<br>three</p>", "<div style='color:red'>one <span style='font-size:20px'>two</span></div>", "<table><tr><td>one</td></tr></table>"] {
        assert!(!converted(html).says_more_than_text, "{html}");
    }
    for html in
        ["<h1>a</h1>", "<ul><li>a</ul>", "<a href='https://a.b'>a</a>", "<b>a</b>", "<code>a</code>", "<pre>a</pre>", "<table><tr><td>a<td>b</table>", "<blockquote>a</blockquote>"]
    {
        assert!(converted(html).says_more_than_text, "{html}");
    }
}

#[test]
fn nested_lists_keep_their_levels_and_numbers() {
    assert_eq!(md("<ol start=9><li>a<ul><li>b<ol><li>c</ol></ul><li>d</ol>"), "9. a\n   - b\n     1. c\n10. d");
    assert_eq!(md("<ul><li>a</li><ul><li>b</li></ul><li>c</li></ul>"), "- a\n  - b\n- c", "a list put straight into a list");
    assert_eq!(md("<ul><li>a<ol start=3><li>b</ol></ul>"), "- a\n\n  3. b", "a list that starts at 3 needs a blank line after text");
    assert_eq!(md("<ul><li>a</ul><ul><li>b</ul>"), "- a\n\n* b", "two lists stay two");
    assert_eq!(md("<ol><li>a</ol><ol><li>b</ol>"), "1. a\n\n1) b");
    assert_eq!(md("<ul><li><ul><li><ul><li></li><li>x</ul></ul></ul>"), "- - - x", "empty items do not add up to a rule");
    assert_eq!(md("<ol><li></li><li>b</ol>"), "2. b");
    assert_eq!(md("<ol start=4294967295><li>a</ol>"), "1. a", "a number Markdown does not read");
    assert_eq!(md("<ul><li>a</ul><ul><li><hr></ul>"), "- a\n\n* ---");
    assert_eq!(md("<li>a<li>b"), "- a\n- b", "items without a list");
    assert_eq!(md("<ul><li><input type=checkbox checked> a<li><input type=checkbox>b</ul>"), "- [x] a\n- [ ] b");
    assert_eq!(md("<ul><li><p>a</p><p>b</p><pre>c\n\nd</pre></ul>"), "- a\n\n  b\n\n  ```\n  c\n\n  d\n  ```");
}

#[test]
fn a_list_in_a_table_stays_in_its_cell() {
    assert_eq!(md("<table><tr><th>a<th>b<tr><td>1<ul><li>x<li>y</ul><td><ol><li>p<li>q</ol></table>"), "| a | b |\n| --- | --- |\n| 1<br>- x<br>- y | 1. p<br>2. q |");
}

#[test]
fn the_first_row_heads_a_table_without_a_header() {
    assert_eq!(md("<table><tr><td>a<td>b<tr><td>1<td>2</table>"), "| a | b |\n| --- | --- |\n| 1 | 2 |");
}

#[test]
fn joined_cells_leave_empty_ones() {
    let html = "<table><tr><th colspan=2>a<th>b<tr><td rowspan=2>1<td>2<td>3<tr><td>4<td rowspan=9>5<tr><td>6</table>";
    assert_eq!(md(html), "| a |  | b |\n| --- | --- | --- |\n| 1 | 2 | 3 |\n|  | 4 | 5 |\n| 6 |  |  |");
}

#[test]
fn absurd_spans_are_held_in() {
    let html = format!("<table><tr>{}</table>", "<td colspan=1000 rowspan=60000>a".repeat(20_000));
    assert_eq!(html_to_markdown(&html), None, "a table with millions of cells is not made");
    let wide = format!("<table><tr>{}{}</table>", "<td colspan=100>a".repeat(100), "<tr><td>b".repeat(10_000));
    assert_eq!(html_to_markdown(&wide), None, "nor one that its short rows would fill up");
    let found = md("<table><tr><td colspan=99999>a<td>b</table>");
    assert_eq!(parse(&found)[0].children[0].children[0].children.len(), 101);
}

#[test]
fn layout_tables_give_up_their_text() {
    assert_eq!(md("<table><tr><td><h1>a</h1><p>b</p></table>"), "# a\n\nb");
    assert_eq!(md("<table><tr><td><table><tr><td>a<td>b</table><td>c</table>"), "| a | b |\n| --- | --- |\n\nc");
}

#[test]
fn code_keeps_its_language_and_spaces() {
    assert_eq!(md("<pre><code class='hljs language-rust'>fn a() {\n    b\n}\n</code></pre>"), "```rust\nfn a() {\n    b\n}\n```");
    assert_eq!(md("<div class='highlight highlight-source-js'><pre>let a</pre></div>"), "```js\nlet a\n```");
    assert_eq!(md("<pre>a\n```\nb</pre>"), "````\na\n```\nb\n````");
    assert_eq!(md("<p>use <code>a`b</code> or <code>`</code></p>"), "use ``a`b`` or `` ` ``");
}

#[test]
fn line_breaks_and_fixed_spaces_stay() {
    assert_eq!(md("<p>a<br>b</p>"), "a\\\nb");
    assert_eq!(md("<p>a<br><br>b<br></p>"), "a\n\nb", "two breaks are a new paragraph");
    assert_eq!(md("<p>5&nbsp;pm 👍🏽 日本</p>"), "5\u{a0}pm 👍🏽 日本");
    assert_eq!(md("<p>a</p><p>&nbsp;</p><p>b</p>"), "a\n\nb");
    assert_eq!(md("<h2>a<br>b</h2>"), "## a b");
    assert_eq!(md("<div style='white-space:pre-wrap'>a\nb</div>"), "a\\\nb");
}

#[test]
fn scripts_styles_and_hidden_parts_are_left_out() {
    let html = "<style>p{}</style><script>x()</script><!-- c --><p>a<span style='display:none'>b</span><span hidden>c</span><span style='mso-hide:all'>d</span></p><noscript>e</noscript><img src='https://t.co/p' width=1 height=1><img src='https://t.co/p' style='width:1px;height:1px'>";
    assert_eq!(md(html), "a");
}

#[test]
fn only_the_copied_fragment_is_read() {
    assert_eq!(md("<p>before <!--StartFragment-->in<!--EndFragment--> after</p>"), "in");
    assert_eq!(md("a<br><hr><img src='https://a.b/c'><!--StartFragment-->in<!--EndFragment--><hr>"), "in");
    assert_eq!(md("<pre>x <!--StartFragment-->code</pre><p>after</p><!--EndFragment-->"), "```\nx code\n```\n\nafter", "a mark in a place that is read whole");
    assert_eq!(md("<p>all <!--StartFragment-->of it</p>"), "all of it", "one mark alone says nothing");
}

#[test]
fn only_safe_links_stay_links() {
    for kept in ["https://a.b/c", "http://a.b", "mailto:me@a.b", "note:abc"] {
        assert_eq!(md(&format!("<a href='{kept}'>x</a>")), format!("[x]({kept})"));
    }
    for dropped in ["javascript:x()", " JaVa\nScript:x()", "file:///c:/x", "data:text/html,x", "/relative", "#part", ""] {
        assert_eq!(md(&format!("<a href='{dropped}'>x</a>")), "x", "{dropped:?}");
    }
    assert_eq!(md("<a href='https://a.b/x y(z'>[a]</a>"), "[\\[a\\]](https://a.b/x%20y\\(z)");
    assert_eq!(md("<a href='https://a.b' title='say \"hi\"'>x</a>"), "[x](https://a.b \"say \\\"hi\\\"\")");
    assert_eq!(md("<a href='https://a.b?x&amp;copy;=1&amp;y'>x</a>"), "[x](https://a.b?x\\&copy;=1&y)");
    assert_eq!(md("<a href='https://a.b'><b>x</b></a> <b>y <a href='https://a.b'>z</a></b>"), "**[x](https://a.b)** **y [z](https://a.b)**");
}

#[test]
fn a_web_picture_keeps_its_address() {
    assert_eq!(md("<img src='https://a.b/c.png' alt='a [cat]'>"), "![a \\[cat\\]](https://a.b/c.png)");
    assert_eq!(md("<img src='https://a.b/c.png' alt='a&#13;&#13;# b\n\nc'>"), "![a # b c](https://a.b/c.png)");
    assert_eq!(md("<img src='file:///c:/x.png' alt='chart'>"), "chart", "a picture on another computer leaves its description");
    assert_eq!(md("<p>wow!<a href='https://a.b'>x</a></p>"), "wow\\![x](https://a.b)");
}

#[test]
fn text_is_escaped_only_where_it_means_something() {
    for same in ["snake_case", "1.5", "a * b", "3 < 4", "a & b", "it costs $5", "[1]", "a | b", "C:\\dir", "#tag", "-5", "~10", "wow!", "a > b", "(x)", "100%", "a+b=c", "R&D"] {
        assert_eq!(md(&format!("<p>{}</p>", same.replace('&', "&amp;").replace('<', "&lt;"))), same);
    }
    for (text, wanted) in [
        ("*a*", "\\*a\\*"),
        ("_a_", "\\_a\\_"),
        ("1. a", "1\\. a"),
        ("# a", "\\# a"),
        ("- a", "\\- a"),
        ("> a", "\\> a"),
        ("---", "\\---"),
        ("`a`", "\\`a\\`"),
        ("[a](b)", "\\[a](b)"),
        ("[a]: b", "\\[a]: b"),
        ("[[a]]", "\\[[a]]"),
        ("$a$", "\\$a$"),
        ("<b>", "\\<b>"),
        ("&amp;", "\\&amp;"),
        ("~~a~~", "\\~\\~a\\~\\~"),
        ("a\\*", "a\\\\\\*"),
    ] {
        assert_eq!(md(&format!("<p>{}</p>", text.replace('&', "&amp;").replace('<', "&lt;"))), wanted);
    }
    assert_eq!(md("<h1>C #</h1>"), "# C \\#");
}

#[test]
fn emphasis_moves_off_spaces_and_signs_it_cannot_stand_on() {
    assert_eq!(md("a<b> b </b>c"), "a **b** c");
    assert_eq!(md("<b>a.</b>b"), "**a**.b");
    assert_eq!(md("<b>a<i>b</i></b>"), "**a*b***");
    assert_eq!(md("<b>a <i>b</b> c</i>"), "**a b** c", "marks that cross keep the bold part");
    assert_eq!(md("a<b><code>b</code></b>c"), "a`b`c", "text wins over a mark that cannot be written");
    assert_eq!(md("<code>foo</code><b><code>bar</code></b>baz"), "`foobar`baz");
    assert_eq!(md("<span style='font-weight:700;font-style:italic;text-decoration:line-through'>a</span>"), "***~~a~~***");
}

#[test]
fn a_windows_clipboard_with_wrong_counts_is_read_whole() {
    let html = "<html><body>\r\n<!--StartFragment--><p>Café <b>日本</b></p><!--EndFragment-->\r\n</body></html>";
    let data = |start: &str, end: &str| {
        format!("Version:0.9\r\nStartHTML:{start}\r\nEndHTML:{end}\r\nStartFragment:{start}\r\nEndFragment:{end}\r\nSourceURL:https://a.b/c:d\r\n{html}\0junk")
    };
    for (start, end) in [("0000000000", "0000000001"), ("-1", "-1"), ("9999999999", "9999999999"), ("", "x"), ("0000000150", "0000000203")] {
        let read = windows_clipboard_html(data(start, end).as_bytes()).unwrap_or_default();
        assert_eq!(read, html, "{start} {end}");
        assert_eq!(md(&read), "Café **日本**");
    }
    assert_eq!(windows_clipboard_html(b"Version:0.9\r\nStartHTML:0"), None);
    assert_eq!(windows_clipboard_html(b""), None);
    assert_eq!(windows_clipboard_html(b"\xff\xfe<p>a"), Some("\u{fffd}\u{fffd}<p>a".to_owned()));
}

#[test]
fn five_thousand_elements_inside_each_other_are_read() {
    for (open, close) in [
        ("<div>", "</div>"),
        ("<b>", "</b>"),
        ("<blockquote>", "</blockquote>"),
        ("<ul><li>", "</li></ul>"),
        ("<font color=red><p>", ""),
        ("<table><tr><td>", "</td></tr></table>"),
        ("<h1><div>", ""),
    ] {
        let html = format!("{}deep{}", open.repeat(5000), close.repeat(5000));
        let found = html_to_markdown(&html);
        assert!(found.is_none_or(|found| found.markdown.contains("deep")), "{open}");
    }
    assert_eq!(md(&format!("{}deep", "<div>".repeat(5000))), "deep");
    assert_eq!(html_to_markdown(&"<div>".repeat(20_000)), None, "deeper than a page can be");
}

#[test]
fn a_page_of_ten_megabytes_is_read_and_a_larger_one_refused() {
    let part = "<p>Water the <b>beds</b> before noon, then <a href=\"https://example.com/a\">read</a> the plan again and write down what grew. The rest of this paragraph is filler text that any page has.</p>\n";
    let html = part.repeat(10 * 1024 * 1024 / part.len() + 1);
    let found = md(&html);
    assert_eq!(found.matches("**beds**").count(), html.matches("<b>").count());
    assert_eq!(html_to_markdown(&" ".repeat(MAX_HTML_BYTES + 1)), None);
}

fn config(cases: u32, seed: u64) -> Config {
    Config { cases, rng_seed: RngSeed::Fixed(seed), failure_persistence: None, max_global_rejects: 1 << 16, ..Config::default() }
}

const TEXT: &[&str] = &[
    "plan", "a", "Z", "日本", "é", "👍🏽", "1", "42", " ", " ", " ", "*", "**", "_", "__", "~", "~~", "`", "``", "[", "]", "[[", "]]", "(", ")", "](", "]:", "!", "<", ">", "<b>",
    "</p>", "&", "&amp;", "&#35;", "\\", "$", "$$", "#", "##", "-", "+", "=", "===", "---", "|", ":", ".", ")", "1.", "3)", "[x]", "[ ]", "\"", "'", "/", "\u{a0}", "\u{2003}",
    "\u{2028}", "。", "“",
];

fn random_text() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(TEXT), 0..14).prop_map(|parts| parts.concat())
}

fn html_text(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;")
}

fn squeezed(text: &str) -> String {
    text.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ").trim().to_owned()
}

fn plain(inlines: &[Inline], out: &mut String) {
    for inline in inlines {
        match &inline.kind {
            InlineKind::Text { text } => out.push_str(text),
            InlineKind::Code { code } => out.push_str(code),
            InlineKind::EscapedDollar => out.push('$'),
            InlineKind::HardBreak => out.push('\n'),
            InlineKind::Html { html } if html == "<br>" => out.push('\n'),
            InlineKind::Strong | InlineKind::Emphasis | InlineKind::Strike | InlineKind::Link { .. } => plain(&inline.children, out),
            other => out.push_str(&format!("{{{other:?}}}")),
        }
    }
}

fn plain_of(block: &Block) -> String {
    let mut out = String::new();
    plain(&block.inlines, &mut out);
    out
}

proptest! {
    #![proptest_config(config(6000, 174))]

    #[test]
    fn any_text_comes_back_as_the_same_text(first in random_text(), second in random_text()) {
        let (a, b) = (squeezed(&first), squeezed(&second));
        prop_assume!(!a.is_empty() && !b.is_empty());
        let (h1, h2) = (html_text(&first), html_text(&second));

        let found = md(&format!("<p>{h1}<br>{h2}</p>"));
        let blocks = parse(&found);
        prop_assert!(blocks.len() == 1 && blocks[0].kind == BlockKind::Paragraph, "{found:?} is {blocks:?}");
        prop_assert_eq!(plain_of(&blocks[0]), format!("{a}\n{b}"), "{:?}", found);

        let found = md(&format!("<h2>{h1}</h2>"));
        let blocks = parse(&found);
        prop_assert!(blocks.len() == 1 && blocks[0].kind == BlockKind::Heading { level: 2 }, "{found:?} is {blocks:?}");
        prop_assert_eq!(plain_of(&blocks[0]), a.clone(), "{:?}", found);

        let found = md(&format!("<ul><li>{h1}<li>{h2}</ul>"));
        let blocks = parse(&found);
        prop_assert!(blocks.len() == 1 && blocks[0].children.len() == 2, "{found:?} is {blocks:?}");
        for (item, wanted) in blocks[0].children.iter().zip([&a, &b]) {
            prop_assert!(item.kind == BlockKind::ListItem { task: None } && item.children.len() == 1, "{found:?}");
            prop_assert_eq!(&plain_of(&item.children[0]), wanted, "{:?}", found);
        }

        let found = md(&format!("<table><tr><th>{h1}<th>{h2}<tr><td>{h2}<td>{h1}</table>"));
        let blocks = parse(&found);
        prop_assert!(blocks.len() == 1 && blocks[0].kind == BlockKind::Table, "{found:?} is {blocks:?}");
        let cells: Vec<String> = blocks[0].children.iter().flat_map(|part| &part.children).flat_map(|row| &row.children).map(plain_of).collect();
        prop_assert_eq!(cells, vec![a.clone(), b.clone(), b.clone(), a.clone()], "{:?}", found);

        let found = md(&format!("<p>{h1}<b>{h2}</b>{h1}<i>{h2}</i><s>{h1}</s><a href='https://a.b/(c'>{h2}</a>{h1}<code>{h2}</code><b><code>{h1}</code></b><i>{h2}</i></p>"));
        let blocks = parse(&found);
        prop_assert!(blocks.len() == 1 && blocks[0].kind == BlockKind::Paragraph, "{found:?} is {blocks:?}");
        prop_assert_eq!(plain_of(&blocks[0]), squeezed(&format!("{first}{second}{first}{second}{first}{second}{first}{second}{first}{second}")), "{:?}", found);
    }
}

type Runs = Vec<(String, String)>;

fn add_run(out: &mut Runs, text: &str, marks: &str) {
    let mut sorted: Vec<&str> = marks.split_inclusive(';').collect();
    sorted.sort_unstable();
    let marks = sorted.concat();
    match out.last_mut() {
        Some((held, before)) if *before == marks => held.push_str(text),
        _ => out.push((text.to_owned(), marks)),
    }
}

fn runs(inlines: &[Inline], marks: &str, out: &mut Runs) {
    for inline in inlines {
        match &inline.kind {
            InlineKind::Text { text } => add_run(out, text, marks),
            InlineKind::EscapedDollar => add_run(out, "$", marks),
            InlineKind::SoftBreak => add_run(out, " ", marks),
            InlineKind::HardBreak => add_run(out, "\n", ""),
            InlineKind::Code { code } => add_run(out, code, &format!("{marks}code;")),
            InlineKind::Strong => runs(&inline.children, &format!("{marks}bold;"), out),
            InlineKind::Emphasis => runs(&inline.children, &format!("{marks}italic;"), out),
            InlineKind::Strike => runs(&inline.children, &format!("{marks}strike;"), out),
            InlineKind::Link { href, title } => runs(&inline.children, &format!("{marks}link {href} {title:?};"), out),
            InlineKind::Image { src, title, alt, .. } => add_run(out, &format!("{{{src} {title:?} {alt}}}"), marks),
            other => add_run(out, &format!("{other:?}"), marks),
        }
    }
}

fn shape(blocks: &[Block], depth: usize, out: &mut String) {
    for block in blocks {
        let kind = match &block.kind {
            BlockKind::BulletList { .. } => "BulletList".to_owned(),
            BlockKind::OrderedList { start, .. } => format!("OrderedList {start}"),
            other => format!("{other:?}"),
        };
        let mut found = Runs::new();
        runs(&block.inlines, "", &mut found);
        out.push_str(&format!("{}{kind} {found:?}\n", "  ".repeat(depth)));
        shape(&block.children, depth + 1, out);
    }
}

fn shape_of(markdown: &str) -> String {
    let mut out = String::new();
    shape(&parse(markdown), 0, &mut out);
    out
}

fn html_inlines(inlines: &[Inline]) -> String {
    let wrap = |tag: &str, inline: &Inline| format!("<{tag}>{}</{tag}>", html_inlines(&inline.children));
    let quoted = |text: &str| html_text(text).replace('"', "&quot;");
    let with_title = |title: &Option<String>| title.as_ref().map_or_else(String::new, |t| format!(" title=\"{}\"", quoted(t)));
    inlines
        .iter()
        .map(|inline| match &inline.kind {
            InlineKind::Text { text } => html_text(text),
            InlineKind::EscapedDollar => "$".to_owned(),
            InlineKind::SoftBreak => "\n".to_owned(),
            InlineKind::HardBreak => "<br>\n".to_owned(),
            InlineKind::Code { code } => format!("<code>{}</code>", html_text(code)),
            InlineKind::Strong => wrap("strong", inline),
            InlineKind::Emphasis => wrap("em", inline),
            InlineKind::Strike => wrap("s", inline),
            InlineKind::Link { href, title } => format!("<a href=\"{}\"{}>{}</a>", quoted(href), with_title(title), html_inlines(&inline.children)),
            InlineKind::Image { src, title, alt, .. } => format!("<img src=\"{}\" alt=\"{}\"{}>", quoted(src), quoted(alt), with_title(title)),
            other => panic!("the generator does not make {other:?}"),
        })
        .collect()
}

fn html_blocks(blocks: &[Block], tight: bool) -> String {
    let all = |tag: &str, block: &Block| format!("<{tag}>\n{}</{tag}>\n", html_blocks(&block.children, false));
    blocks
        .iter()
        .map(|block| match &block.kind {
            BlockKind::Paragraph if tight => html_inlines(&block.inlines) + "\n",
            BlockKind::Paragraph => format!("<p>{}</p>\n", html_inlines(&block.inlines)),
            BlockKind::Heading { level } => format!("<h{level}>{}</h{level}>\n", html_inlines(&block.inlines)),
            BlockKind::Quote => all("blockquote", block),
            BlockKind::BulletList { tight } => format!("<ul>\n{}</ul>\n", html_items(&block.children, *tight)),
            BlockKind::OrderedList { start, tight } => format!("<ol start=\"{start}\">\n{}</ol>\n", html_items(&block.children, *tight)),
            BlockKind::CodeFence { info, code } if info.is_empty() => format!("<pre><code>{}</code></pre>\n", html_text(code)),
            BlockKind::CodeFence { info, code } => format!("<pre><code class=\"language-{info}\">{}</code></pre>\n", html_text(code)),
            BlockKind::Rule => "<hr>\n".to_owned(),
            BlockKind::Table => all("table", block),
            BlockKind::TableHead => all("thead", block),
            BlockKind::TableBody => all("tbody", block),
            BlockKind::TableRow => all("tr", block),
            BlockKind::TableCell { header, align } => {
                let tag = if *header { "th" } else { "td" };
                let side = match align {
                    Align::None => "",
                    Align::Left => " style=\"text-align:left\"",
                    Align::Right => " style=\"text-align:right\"",
                    Align::Center => " style=\"text-align:center\"",
                };
                format!("<{tag}{side}>{}</{tag}>\n", html_inlines(&block.inlines))
            }
            other => panic!("the generator does not make {other:?}"),
        })
        .collect()
}

fn html_items(items: &[Block], tight: bool) -> String {
    let mark = |task: Option<bool>| task.map_or("", |done| if done { "<input type=\"checkbox\" checked disabled> " } else { "<input type=\"checkbox\" disabled> " });
    items
        .iter()
        .map(|item| match item.kind {
            BlockKind::ListItem { task } => format!("<li>{}{}</li>\n", mark(task), html_blocks(&item.children, tight || task.is_some())),
            _ => String::new(),
        })
        .collect()
}

const WORDS: &[&str] = &[
    "plan",
    "snake_case",
    "1.5",
    "2 * 3",
    "日本語",
    "👍🏽 ok",
    "a & b",
    "R&amp;D",
    "\\*not\\*",
    "x < y",
    "\\[a\\](b)",
    "it costs \\$5",
    "\\$x$",
    "C:\\\\new",
    "1\\. one",
    "\\# two",
    "(so)",
    "end.",
    "a\u{a0}b",
    "**bold**",
    "**two words**",
    "*soft*",
    "***both***",
    "**bold *and* soft**",
    "*soft **and** bold*",
    "~~gone~~",
    "~~gone **and** bold~~",
    "`code`",
    "`` a`b ``",
    "`a|b`",
    "**`code`**",
    "[link](https://a.b/c)",
    "[**bold** link](https://a.b/(c))",
    "[link](https://a.b/%20x \"a \\\"title\\\"\")",
    "**[all](https://a.b)**",
    "**one\\\ntwo**",
    "![cat](https://a.b/c.png)",
    "[![cat](https://a.b/c.png)](https://a.b)",
    "[mail](mailto:me@a.b)",
    "[note](note:n1)",
];

fn line(max: usize) -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(WORDS), 1..max).prop_map(|words| words.join(" "))
}

fn prefixed(text: &str, first: &str, rest: &str) -> String {
    text.split('\n')
        .enumerate()
        .map(|(i, line)| {
            if i == 0 {
                format!("{first}{line}")
            } else if line.is_empty() {
                rest.trim_end().to_owned()
            } else {
                format!("{rest}{line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn leaf() -> impl Strategy<Value = String> {
    let cell = line(4).prop_map(|text| text.replace('|', "\\|"));
    let table = (prop::collection::vec(prop::collection::vec(cell, 3), 1..4), prop::sample::select(&["| --- | :-- | --: |", "|:-:|---|---|"])).prop_map(|(rows, marks)| {
        let mut lines: Vec<String> = rows.into_iter().map(|row| format!("| {} |", row.join(" | "))).collect();
        lines.insert(1, marks.to_owned());
        lines.join("\n")
    });
    let fence = (prop::sample::select(&["", "rust", "c++"]), prop::sample::select(&["let a = 1;", "a\n\n  b\n\tc", "# x\n- y", "<b> & `c`"]))
        .prop_map(|(info, code)| format!("~~~{info}\n{code}\n~~~"));
    prop_oneof![
        4 => line(8),
        1 => (line(4), line(4)).prop_map(|(a, b)| format!("{a}\\\n{b}")),
        1 => (line(4), line(4)).prop_map(|(a, b)| format!("{a}\n{b}")),
        2 => (1..7usize, line(5)).prop_map(|(level, text)| format!("{} {text}", "#".repeat(level))),
        1 => fence,
        1 => Just("***".to_owned()),
        1 => table,
    ]
}

fn document() -> impl Strategy<Value = String> {
    let block = leaf().prop_recursive(3, 24, 4, |inner| {
        let body = prop::collection::vec(inner, 1..3).prop_map(|blocks| blocks.join("\n\n"));
        prop_oneof![
            body.clone().prop_map(|text| prefixed(&text, "> ", "> ")),
            prop::collection::vec(body.clone(), 1..4).prop_map(|items| items.iter().map(|item| prefixed(item, "- ", "  ")).collect::<Vec<_>>().join("\n")),
            (0..12usize, prop::collection::vec(body, 1..4)).prop_map(|(start, items)| {
                let mark = |i: usize| format!("{}. ", start + i);
                items.iter().enumerate().map(|(i, item)| prefixed(item, &mark(i), &" ".repeat(mark(i).len()))).collect::<Vec<_>>().join("\n")
            }),
            prop::collection::vec((any::<bool>(), line(4)), 1..4).prop_map(|items| items
                .iter()
                .map(|(done, text)| format!("- [{}] {text}", if *done { "x" } else { " " }))
                .collect::<Vec<_>>()
                .join("\n")),
        ]
    });
    prop::collection::vec(block, 1..5).prop_map(|blocks| blocks.join("\n\n"))
}

proptest! {
    #![proptest_config(config(3000, 1740))]

    #[test]
    fn markdown_shown_as_html_comes_back_the_same(markdown in document()) {
        let html = html_blocks(&parse(&markdown), false);
        let found = md(&html);
        prop_assert_eq!(shape_of(&found), shape_of(&markdown), "\n{}\n---\n{}\n---\n{}", markdown, html, found);
    }
}

const TAGS: &[&str] = &[
    "a",
    "b",
    "blockquote",
    "br",
    "caption",
    "code",
    "col",
    "dd",
    "del",
    "div",
    "dl",
    "em",
    "h1",
    "h3",
    "head",
    "hr",
    "html",
    "body",
    "i",
    "img",
    "input",
    "li",
    "ol",
    "p",
    "pre",
    "script",
    "select",
    "span",
    "style",
    "svg",
    "table",
    "tbody",
    "td",
    "template",
    "textarea",
    "tfoot",
    "th",
    "title",
    "tr",
    "ul",
    "math",
    "frameset",
    "option",
    "button",
    "font",
    "nobr",
    "form",
    "plaintext",
];
const ATTRS: &[&str] = &[
    "",
    " hidden",
    " href='https://a.b'",
    " href='https://a.b/(\\' title='`$|'",
    " src='https://a.b/c.png' alt='*$x$]'",
    " type=checkbox checked",
    " colspan=3",
    " rowspan=4",
    " start=4294967295",
    " start=-1",
    " class='language-`x'",
    " style='white-space:pre;font-family:monospace'",
    " style='font-weight:700'",
    " style='mso-list:l0 level3 lfo1'",
    " style='mso-list:Ignore'",
    " style='mso-list:l0 level99999999999999999999'",
    " style='text-decoration:line-through;;:'",
    " width=1 height=1",
];

fn markup() -> impl Strategy<Value = String> {
    let tag = (prop::sample::select(TAGS), prop::sample::select(ATTRS), 0..5u8).prop_map(|(tag, attrs, kind)| match kind {
        0 | 1 => format!("</{tag}>"),
        2 => format!("<{tag}{attrs}/>"),
        _ => format!("<{tag}{attrs}>"),
    });
    let odd = prop::sample::select(
        &[
            "<!--StartFragment-->",
            "<!--EndFragment-->",
            "<!--",
            "-->",
            "<![CDATA[",
            "]]>",
            "<![if !x]>",
            "<!DOCTYPE html>",
            "<?xml?>",
            "<",
            "</",
            "&",
            "&#0;",
            "&#x10FFFF;",
            "\0",
            "\r",
            "\n",
        ][..],
    )
    .prop_map(str::to_owned);
    let part = prop_oneof![6 => tag, 1 => odd, 3 => random_text()];
    prop::collection::vec(part, 0..60).prop_map(|parts| parts.concat())
}

proptest! {
    #![proptest_config(config(6000, 17400))]

    #[test]
    fn no_html_makes_it_panic(html in markup()) {
        let found = md(&html);
        parse(&found);
    }
}

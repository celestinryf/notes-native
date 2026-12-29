use notes_core::details::{Details, drawn_parts, find, is_closer, read_opener};
use notes_core::markdown::parse_with_tags;

fn found(note: &str) -> Vec<(usize, usize, bool)> {
    find(note, &parse_with_tags(note)).into_iter().map(|Details { opener, closer, starts_open }| (opener, closer, starts_open)).collect()
}

fn parts(source: &str) -> Option<(bool, String, String, bool)> {
    read_opener(source).map(|o| (o.starts_open, source[o.summary].to_owned(), source[o.rest].to_owned(), o.closed))
}

#[test]
fn an_opener_gives_its_summary_and_what_follows_it() {
    let s = str::to_owned;
    assert_eq!(parts("<details>\n<summary>Title</summary>"), Some((false, s("Title"), s(""), false)));
    assert_eq!(parts("<DETAILS OPEN><SUMMARY> A <b>b</b> </SUMMARY>\nmore\ntext</details>\n"), Some((true, s("A <b>b</b>"), s("more\ntext"), true)));
    assert_eq!(parts("<details open=\"\">\n<summary>a\nb</summary>"), Some((true, s("a\nb"), s(""), false)));
    for source in [
        "<details>",
        "<details>\ntext",
        "<details class=\"x\"><summary>a</summary>",
        "<details><summary>a",
        "<details><summary>a</summary><details><summary>b</summary></details></details>",
        "<div><details><summary>a</summary></details></div>",
        "<details-x><summary>a</summary>",
    ] {
        assert_eq!(parts(source), None, "{source}");
    }
    assert!(is_closer("</details>") && is_closer(" </DETAILS >\n") && !is_closer("</details> x") && !is_closer("<details>"));
}

#[test]
fn an_opener_and_its_end_are_found_across_blocks() {
    assert_eq!(found("a\n\n<details>\n<summary>S</summary>\n\nb\n\n- c\n\n</details>\n\nd"), [(1, 4, false)]);
    assert_eq!(found("<details open><summary>S</summary>b</details>"), [(0, 0, true)]);
    assert_eq!(found("<details>\n<summary>A</summary>\n\n<details>\n<summary>B</summary>\n\nb\n\n</details>\n\n</details>"), [(0, 4, false), (1, 3, false)], "one inside another");
}

#[test]
fn details_without_an_end_or_with_tangled_tags_stay_as_source() {
    assert_eq!(found("<details>\n<summary>S</summary>\n\nb"), []);
    assert_eq!(found("b\n\n</details>"), []);
    assert_eq!(found("<details>\n<summary>A</summary>\n\nb\n\n</details>\n<details>\n<summary>B</summary>\n\nc\n\n</details>"), []);
    assert_eq!(found("- <details>\n  <summary>S</summary>\n\n  b\n\n  </details>"), [], "only blocks of the note itself fold");
}

#[test]
fn the_summary_and_the_text_after_it_are_read_with_their_tags_in_place() {
    let note = "a\n\n<details>\n<summary>S <u>u</u> *x* & <y</summary>\ntext\n</details>\n";
    let blocks = parse_with_tags(note);
    let (summary, rest) = drawn_parts(note, &blocks[1]).expect("a summary");
    assert_eq!(&note[summary.range.clone()], "S <u>u</u> *x* & <y");
    assert_eq!(summary.inlines.iter().map(|i| &note[i.range.clone()]).collect::<Vec<_>>(), ["S ", "<u>u</u>", " *x* & <y"]);
    assert_eq!(rest.map(|r| note[r.range].to_owned()), Some("text".to_owned()));
}

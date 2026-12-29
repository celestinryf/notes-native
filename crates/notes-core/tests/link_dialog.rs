use notes_core::link_dialog::{
    AS_TYPED_KEYS, CURRENT_LINK_KEYS, LINK_ROWS, LinkChoice, LinkNote, WEB_ADDRESS_KEYS, WebAddress, destination, escape_label, link_around, link_choices, link_range,
    matching_notes, note_id_of, remove_link, set_link, web_address,
};
use notes_core::markdown::{parse, parse_with_tags};
use notes_core::source_edit::Edit;

fn row(id: &str, title: &str) -> LinkNote {
    LinkNote { id: id.to_owned(), title: title.to_owned(), folder_id: None, updated_at: 1, locked: false, trashed: false }
}

fn rows() -> Vec<LinkNote> {
    vec![
        row("a", "Garden plan"),
        row("b", "Groceries"),
        row("c", "Plan for the garden shed"),
        LinkNote { trashed: true, ..row("d", "Old") },
        LinkNote { locked: true, ..row("e", "Secret plan") },
    ]
}

fn when(_: i64) -> String {
    "1 minute ago".to_owned()
}

fn choices(text: &str, rows: &[LinkNote], skip: Option<&str>, limit: usize) -> Vec<LinkChoice> {
    link_choices(text, rows, skip, limit, None, &when)
}

fn hrefs(choices: &[LinkChoice]) -> Vec<&str> {
    choices.iter().map(|c| c.href.as_str()).collect()
}

fn ids<'a>(notes: &[&'a LinkNote]) -> Vec<&'a str> {
    notes.iter().map(|n| n.id.as_str()).collect()
}

fn web(href: &str, certain: bool) -> Option<WebAddress> {
    Some(WebAddress { href: href.to_owned(), certain })
}

#[test]
fn web_address_a_scheme_or_www_is_surely_an_address_a_bare_domain_only_maybe_words_are_not() {
    assert_eq!(web_address("https://example.com/a?b=1"), web("https://example.com/a?b=1", true));
    assert_eq!(web_address("  mailto:me@example.com "), web("mailto:me@example.com", true));
    assert_eq!(web_address("note://abc"), web("note://abc", true));
    assert_eq!(web_address("www.example.com"), web("https://www.example.com", true));
    assert_eq!(web_address("example.org/path"), web("https://example.org/path", false));
    assert_eq!(web_address("localhost.dev:8080"), web("https://localhost.dev:8080", false));
    assert_eq!(web_address("README.md"), web("https://README.md", false));
    assert_eq!(web_address("tel:+15551234"), web("tel:+15551234", true));
    assert_eq!(web_address("file://C:/notes/a.pdf"), web("file://C:/notes/a.pdf", true));
    for text in ["", "   ", "garden plan", "plan", "a.b", "1.5", "https://has space.com", "www.", "Re:Plan", "TODO:fix", r"C:\notes\a.pdf", "#section", "../a.md"] {
        assert_eq!(web_address(text), None, "{text:?}");
    }
}

#[test]
fn matching_notes_skips_the_open_note_and_the_trash_keeps_the_given_order_without_a_query_and_ranks_a_title_that_starts_with_the_query_first() {
    let rows = rows();
    assert_eq!(ids(&matching_notes(&rows, "", Some("b"), 10)), ["a", "c", "e"]);
    assert_eq!(ids(&matching_notes(&rows, "", None, 2)), ["a", "b"]);
    assert_eq!(ids(&matching_notes(&rows, "plan", None, 10)), ["c", "a", "e"]);
    assert_eq!(ids(&matching_notes(&rows, "  gar ", None, 10))[0], "a");
    assert!(matching_notes(&rows, "zzz", None, 10).is_empty());
    assert!(matching_notes(&rows, "old", None, 10).is_empty(), "a note in the trash is never offered");
}

#[test]
fn link_choices_notes_link_as_note_urls_a_locked_one_shows_the_lock_and_the_time_is_on_the_right() {
    let found = choices("plan", &rows(), None, 6);
    assert_eq!(hrefs(&found), ["note://c", "note://a", "note://e"]);
    assert_eq!(found[2].icon, "lock");
    assert_eq!(found[0].icon, "notebook-text");
    assert_eq!(found[0].note_id.as_deref(), Some("c"));
    assert!(!found[0].keys.is_empty());
}

#[test]
fn link_choices_a_sure_address_comes_first_a_bare_domain_comes_after_the_notes_the_address_counts_toward_the_limit() {
    let sure = choices("https://garden.example", &rows(), None, 6);
    assert_eq!(sure.iter().map(|c| (c.href.as_str(), c.note_id.clone())).collect::<Vec<_>>(), [("https://garden.example", None)]);
    assert_eq!(sure[0].keys, WEB_ADDRESS_KEYS);
    let many: Vec<LinkNote> = (0..10).map(|i| row(&format!("n{i}"), &format!("readme.md notes {i}"))).collect();
    let maybe = choices("readme.md", &many, None, 6);
    assert_eq!(maybe.len(), 6);
    assert_eq!(maybe[..5].iter().map(|c| c.note_id.as_deref().unwrap_or_default()).collect::<Vec<_>>(), ["n0", "n1", "n2", "n3", "n4"]);
    assert_eq!(maybe[5].href, "https://readme.md");
}

#[test]
fn link_choices_an_empty_field_offers_the_most_recent_notes_nothing_matching_offers_nothing() {
    assert_eq!(choices("", &rows(), Some("a"), 6).iter().map(|c| c.note_id.as_deref().unwrap_or_default()).collect::<Vec<_>>(), ["b", "c", "e"]);
    assert!(choices("qqqq", &rows(), None, 6).is_empty());
}

#[test]
fn link_choices_other_spaceless_text_that_looks_like_a_link_is_offered_last_as_typed_a_plain_word_is_not() {
    for text in ["#section", "../walks/a.md", "Re:Plan", r"C:\notes\a.pdf"] {
        let found = choices(text, &rows(), None, 6);
        let last = found.last().expect("a row");
        assert_eq!((last.href.as_str(), last.keys.as_str(), last.note_id.as_deref()), (text, AS_TYPED_KEYS, None), "{text}");
    }
    assert!(choices("garden", &rows(), None, 6).iter().all(|c| c.note_id.is_some()), "a word without link characters is only a search");
    assert_eq!(hrefs(&choices("Plan:2", &[row("p", "Plan:2 spring")], None, 6)), ["note://p", "Plan:2"], "a matching note comes before the text as typed");
    assert!(!choices("Plan:", &rows(), None, 6).iter().any(|c| c.keys == AS_TYPED_KEYS), "a colon with nothing after it is not a link");
}

#[test]
fn link_choices_a_sure_address_and_matching_notes_share_the_limit_the_address_first() {
    let many: Vec<LinkNote> = (0..8).map(|i| row(&format!("w{i}"), &format!("www.example.com notes {i}"))).collect();
    assert_eq!(hrefs(&choices("www.example.com", &many, None, 3)), ["https://www.example.com", "note://w0", "note://w1"]);
    assert_eq!(hrefs(&choices("www.example.com", &many, None, 1)), ["https://www.example.com"]);
}

#[test]
fn link_choices_a_note_row_carries_its_folder_an_address_row_has_none() {
    let found = choices("walk", &[LinkNote { folder_id: Some("f1".to_owned()), ..row("x", "Walk log") }, row("y", "Walks")], None, 6);
    assert_eq!(found.iter().map(|c| (c.note_id.as_deref(), c.folder_id.as_deref())).collect::<Vec<_>>(), [(Some("y"), None), (Some("x"), Some("f1"))]);
    assert_eq!(choices("https://a.example", &[], None, 6)[0].folder_id, None);
}

#[test]
fn link_choices_an_existing_link_that_is_not_a_note_opens_as_the_first_row_exactly_as_written_until_the_text_changes() {
    for current in ["foo", "foo.com", "my-page", "https://example.com/a"] {
        let found = link_choices(current, &rows(), None, 6, Some(current), &when);
        assert_eq!((found[0].href.as_str(), found[0].keys.as_str()), (current, CURRENT_LINK_KEYS), "{current}");
        assert_eq!(found.iter().filter(|c| c.href == current).count(), 1, "offered once");
    }
    assert!(!link_choices("foo.co", &rows(), None, 6, Some("foo.com"), &when).iter().any(|c| c.keys == CURRENT_LINK_KEYS), "gone once the text is edited");
    assert!(!link_choices("plan", &rows(), None, 6, Some("note://c"), &when).iter().any(|c| c.keys == CURRENT_LINK_KEYS), "a note link is chosen through its note row");
}

#[test]
fn link_choices_numbers_and_abbreviations_are_searches_not_links_typed() {
    for text in ["1.5", "v1.2", "e.g.", "Dr."] {
        assert!(!choices(text, &rows(), None, 6).iter().any(|c| c.keys == AS_TYPED_KEYS), "{text}");
    }
}

#[test]
fn a_bare_domain_goes_last_mailto_is_certain_and_text_with_a_space_is_never_a_web_address() {
    let found = choices("garden.example", &[row("g", "garden.example notes")], None, 6);
    assert_eq!(hrefs(&found), ["note://g", "https://garden.example"]);
    assert_eq!(web_address("mailto:sam@example.com"), web("mailto:sam@example.com", true));
    assert_eq!(hrefs(&choices("mailto:sam@example.com", &rows(), None, 6))[0], "mailto:sam@example.com");
    for text in ["https://example.com/a b", "www.example .com", "garden plan.md"] {
        assert_eq!(web_address(text), None, "{text}");
        assert!(!choices(text, &rows(), None, 6).iter().any(|c| c.note_id.is_none()), "{text}");
    }
}

#[test]
fn at_most_six_rows_are_offered() {
    let many: Vec<LinkNote> = (0..20).map(|i| row(&format!("m{i}"), &format!("Garden {i}"))).collect();
    assert_eq!(LINK_ROWS, 6);
    assert_eq!(choices("", &many, None, LINK_ROWS).len(), 6);
    assert_eq!(choices("garden", &many, None, LINK_ROWS).len(), 6);
    let addresses: Vec<LinkNote> = (0..20).map(|i| row(&format!("w{i}"), &format!("www.garden.example {i}"))).collect();
    assert_eq!(choices("www.garden.example", &addresses, None, LINK_ROWS).len(), 6);
    let paths: Vec<LinkNote> = (0..20).map(|i| row(&format!("p{i}"), &format!("garden/beds {i}"))).collect();
    let typed = choices("garden/beds", &paths, None, LINK_ROWS);
    assert_eq!(typed.len(), 6);
    assert_eq!(typed[5].keys, AS_TYPED_KEYS);
}

#[test]
fn a_note_url_gives_its_id() {
    assert_eq!(note_id_of("note://abc"), Some("abc"));
    assert_eq!(note_id_of("note://"), None);
    assert_eq!(note_id_of("https://abc"), None);
}

fn edit_with(text: &str, selection: std::ops::Range<usize>, href: &str) -> (String, Edit) {
    let edit = set_link(text, &parse(text), &selection, href).expect("an edit");
    let mut out = text.to_owned();
    out.replace_range(edit.range.clone(), &edit.text);
    (out, edit)
}

#[test]
fn a_selection_is_wrapped_in_a_link_and_stays_selected() {
    let text = "Move the herbs before spring.";
    let at = text.find("before spring").expect("the words");
    let (out, edit) = edit_with(text, at..at + "before spring".len(), "https://example.com/trails");
    assert_eq!(out, "Move the herbs [before spring](https://example.com/trails).");
    assert_eq!(&out[edit.selection.clone()], "before spring");
    let (backwards, _) = edit_with(text, at + "before spring".len()..at, "note://n1");
    assert_eq!(backwards, "Move the herbs [before spring](note://n1).");
}

#[test]
fn a_selection_with_brackets_is_escaped_and_an_odd_address_is_wrapped_in_angle_brackets() {
    let text = "see list] and [more";
    let (out, _) = edit_with(text, 4..text.len(), "https://example.com/a b");
    assert_eq!(out, r"see [list\] and \[more](<https://example.com/a b>)");
    assert_eq!(escape_label(r"a\]b]"), r"a\]b\]");
    assert_eq!(destination("https://example.com/a_(b)"), "https://example.com/a_(b)");
    assert_eq!(destination("a)b"), "<a)b>");
    assert_eq!(destination(""), "<>");
    let parsed = parse(&out);
    let link = link_around(&parsed, &(6..6)).expect("the new link parses");
    assert_eq!(link.href, "https://example.com/a%20b");
}

#[test]
fn the_destination_of_an_existing_link_is_replaced_and_its_text_and_title_stay() {
    let (plain, edit) = edit_with("[a](b)", 2..2, "https://c.example");
    assert_eq!(plain, "[a](https://c.example)");
    assert_eq!(&plain[edit.selection], "a");
    let (bold, _) = edit_with("**see [the plan](old) now**", 9..9, "note://n2");
    assert_eq!(bold, "**see [the plan](note://n2) now**");
    let (inside_bold_label, _) = edit_with("[**bold** text](old)", 3..3, "new");
    assert_eq!(inside_bold_label, "[**bold** text](new)");
    let (titled, _) = edit_with("[a](b \"The \\\"title\\\"\")", 1..1, "c");
    assert_eq!(titled, "[a](c \"The \\\"title\\\"\")");
    assert_eq!(
        parse(&titled).first().and_then(|b| b.inlines.first()).map(|i| i.kind.clone()),
        parse("[a](c \"The \\\"title\\\"\")").first().and_then(|b| b.inlines.first()).map(|i| i.kind.clone())
    );
    let (auto, _) = edit_with("go <https://a.example> now", 5..5, "https://b.example");
    assert_eq!(auto, "go [https://a.example](https://b.example) now");
}

#[test]
fn removing_a_link_keeps_its_text_and_nothing_happens_without_a_link_or_a_selection() {
    let text = "Try [garlic in October](https://example.com) soon.";
    let edit = remove_link(text, &parse(text), &(8..8)).expect("an edit");
    let mut out = text.to_owned();
    out.replace_range(edit.range.clone(), &edit.text);
    assert_eq!(out, "Try garlic in October soon.");
    assert_eq!(&out[edit.selection], "garlic in October");
    assert_eq!(remove_link("no link here", &parse("no link here"), &(3..3)), None);
    assert_eq!(set_link("no link here", &parse("no link here"), &(3..3), "x"), None);
}

#[test]
fn a_selection_that_overlaps_a_link_changes_that_links_address() {
    let text = "Move the herbs [before spring](x) now";
    let at = text.find("herbs").expect("the words");
    let (out, _) = edit_with(text, at..at + "herbs [bef".len(), "https://y.example");
    assert_eq!(out, "Move the herbs [before spring](https://y.example) now");
    let (wider, _) = edit_with(text, 0..text.len(), "z");
    assert_eq!(wider, "Move the herbs [before spring](z) now");
    let removed = remove_link(text, &parse(text), &(0..8)).map(|e| e.range);
    assert_eq!(removed, None, "a selection away from the link removes nothing");
}

#[test]
fn a_selection_across_blocks_or_over_a_heading_marker_cannot_be_linked() {
    let text = "First para\n\nSecond para";
    assert_eq!(link_range(&parse(text), &(6..18)), None);
    assert_eq!(set_link(text, &parse(text), &(6..18), "x"), None);
    let heading = "## Plans";
    assert_eq!(link_range(&parse(heading), &(0..8)), None, "the heading marker is not link text");
    assert_eq!(link_range(&parse(heading), &(3..8)), Some(3..8));
    let list = "- one\n- two";
    assert_eq!(link_range(&parse(list), &(2..11)), None);
    let code = "```\nlet a = 1;\n```";
    assert_eq!(link_range(&parse(code), &(4..7)), None, "code blocks take no links");
}

#[test]
fn a_selection_that_cuts_a_code_span_or_bold_grows_to_cover_it() {
    let text = "run `npm test` and **then go** home";
    let inside = text.find("npm").expect("the code");
    assert_eq!(link_range(&parse(text), &(inside..inside + 3)), Some(inside - 1..inside + "npm test`".len()));
    let (code, _) = edit_with(text, inside..inside + 3, "x");
    assert_eq!(code, "run [`npm test`](x) and **then go** home");
    let then = text.find("then").expect("the bold");
    let (inside_bold, _) = edit_with(text, then..then + 4, "x");
    assert_eq!(inside_bold, "run `npm test` and **[then](x) go** home", "a selection inside bold stays inside it");
    let and = text.find("and").expect("the words");
    let (across, _) = edit_with(text, and..then + 4, "x");
    assert_eq!(across, "run `npm test` [and **then go**](x) home");
}

#[test]
fn text_right_after_an_exclamation_mark_becomes_a_link_not_a_picture() {
    let text = "Hi!there";
    let (out, edit) = edit_with(text, 3..8, "x");
    assert_eq!(out, r"Hi\![there](x)");
    assert_eq!(&out[edit.selection], "there");
    assert!(parse(&out)[0].inlines.iter().any(|i| matches!(i.kind, notes_core::markdown::InlineKind::Link { .. })));
}

#[test]
fn a_selection_that_cuts_an_html_tag_grows_to_cover_it() {
    let blocks = parse_with_tags("a<br>b <u>word</u> c");
    assert_eq!(link_range(&blocks, &(2..4)), Some(1..5));
    assert_eq!(link_range(&blocks, &(11..13)), Some(11..13), "text inside a pair stays inside it");
    for cut in [8..12, 9..12, 12..15, 12..18] {
        assert_eq!(link_range(&blocks, &cut), Some(7..18), "{cut:?}");
    }
}

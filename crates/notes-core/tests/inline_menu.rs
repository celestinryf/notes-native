use notes_core::dates::{DateStyle, Dates};
use notes_core::inline_menu::{
    BlockItem, PICKER_LIMIT, PickerNote, SLASH_ITEMS, TABLE, Trigger, TriggerKind, apply_item, detect_trigger, escape_link_text, items_for, link_edit, new_note_query, note_link,
    picker_notes, slash_items,
};
use notes_core::markdown::{BlockKind, parse};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};

#[path = "support/zones.rs"]
mod zones;
use zones::{en_us, zone};

fn at_end(text: &str) -> Option<Trigger> {
    detect_trigger(text, &parse(text), &(text.len()..text.len()))
}

fn slash(query: &str, start: usize, end: usize) -> Option<Trigger> {
    Some(Trigger { kind: TriggerKind::Slash, query: query.to_owned(), range: start..end, in_table: false })
}

#[test]
fn a_slash_opens_the_block_menu_at_a_line_start_or_after_a_space() {
    assert_eq!(at_end("/"), slash("", 0, 1));
    assert_eq!(at_end("Ideas /che"), slash("che", 6, 10));
    assert_eq!(at_end("- /"), slash("", 2, 3));
    assert_eq!(at_end("## /hea"), slash("hea", 3, 7));
    assert_eq!(at_end("First\n/ta"), slash("ta", 6, 9));
    assert_eq!(at_end("/two words"), slash("two words", 0, 10));
}

#[test]
fn a_slash_after_a_letter_or_with_a_long_query_opens_nothing() {
    assert_eq!(at_end("and/or"), None);
    assert_eq!(at_end(&format!("/{}", "a".repeat(20))).map(|t| t.query.len()), Some(20));
    assert_eq!(at_end(&format!("/{}", "a".repeat(21))), None);
    assert_eq!(at_end("/two words more"), None);
    assert_eq!(at_end("/a-b"), None);
}

#[test]
fn nothing_opens_in_code() {
    assert_eq!(at_end("```\n/"), None);
    assert_eq!(at_end("    indented\n    /"), None);
    let span = "Run `ls /` now";
    let inside = span.find("/`").map(|i| i + 1).unwrap_or_default();
    assert_eq!(detect_trigger(span, &parse(span), &(inside..inside)), None);
}

#[test]
fn nothing_opens_with_a_selection() {
    let text = "Ideas /";
    assert_eq!(detect_trigger(text, &parse(text), &(0..text.len())), None);
}

#[test]
fn double_brackets_open_the_note_picker_up_to_sixty_characters() {
    let sixty = format!("See [[{}", "g".repeat(60));
    let trigger = at_end(&sixty).expect("the picker opens");
    assert_eq!((trigger.kind, trigger.query.len(), trigger.range.clone()), (TriggerKind::Link, 60, 4..sixty.len()));
    assert_eq!(at_end(&format!("See [[{}", "g".repeat(61))), None);
    assert_eq!(at_end("See [[gro]"), None);
    assert_eq!(at_end("See [[a]b"), None);
    assert_eq!(at_end("See [[gro").map(|t| t.query), Some("gro".to_owned()));
    assert_eq!(at_end("[[").map(|t| (t.query, t.range)), Some((String::new(), 0..2)));
}

#[test]
fn an_empty_query_keeps_notes_app_menu_order() {
    let titles: Vec<&str> = slash_items("").iter().map(|i| i.title).collect();
    assert_eq!(
        titles,
        [
            "Heading 1",
            "Heading 2",
            "Heading 3",
            "Text",
            "Checklist",
            "Bulleted list",
            "Numbered list",
            "Quote",
            "Code block",
            "Table",
            "Divider",
            "Formula",
            "Picture",
            "Attach files…",
            "Today's date",
            "Link to a note"
        ]
    );
    assert_eq!(SLASH_ITEMS.iter().filter(|i| i.title == "Formula").count(), 1);
}

#[test]
fn che_ranks_checklist_first() {
    let found: Vec<&str> = slash_items("che").iter().map(|i| i.title).collect();
    assert_eq!(found.first(), Some(&"Checklist"));
    assert!(slash_items("zzzz").is_empty());
}

fn choose(text: &str, item: BlockItem) -> (String, usize) {
    let trigger = at_end(text).expect("the menu opens");
    let edit = apply_item(text, &trigger.range, item, "December 22, 2026");
    (edit.apply(text), edit.selection.start)
}

fn caret_marked(text: &str, at: usize) -> String {
    format!("{}|{}", &text[..at], &text[at..])
}

fn chosen(text: &str, item: BlockItem) -> String {
    let (out, at) = choose(text, item);
    caret_marked(&out, at)
}

#[test]
fn line_markers_on_an_empty_line() {
    assert_eq!(chosen("Intro\n\n/", BlockItem::Heading1), "Intro\n\n# |");
    assert_eq!(chosen("/", BlockItem::Heading2), "## |");
    assert_eq!(chosen("/", BlockItem::Heading3), "### |");
    assert_eq!(chosen("/", BlockItem::Checklist), "- [ ] |");
    assert_eq!(chosen("/", BlockItem::Bullets), "- |");
    assert_eq!(chosen("/", BlockItem::Numbers), "1. |");
    assert_eq!(chosen("/", BlockItem::Quote), "> |");
    assert_eq!(chosen("/", BlockItem::Text), "|");
}

#[test]
fn line_markers_on_a_line_with_text() {
    assert_eq!(chosen("Groceries /", BlockItem::Heading1), "# Groceries |");
    assert_eq!(chosen("Groceries /h2", BlockItem::Heading2), "## Groceries |");
    assert_eq!(chosen("Buy milk /", BlockItem::Checklist), "- [ ] Buy milk |");
    assert_eq!(chosen("Buy milk /", BlockItem::Bullets), "- Buy milk |");
    assert_eq!(chosen("Buy milk /", BlockItem::Numbers), "1. Buy milk |");
    assert_eq!(chosen("Said so /", BlockItem::Quote), "> Said so |");
    assert_eq!(chosen("Plain /", BlockItem::Text), "Plain |");
}

#[test]
fn line_markers_replace_a_different_marker() {
    assert_eq!(chosen("- Buy milk /", BlockItem::Heading2), "## Buy milk |");
    assert_eq!(chosen("# Title /", BlockItem::Bullets), "- Title |");
    assert_eq!(chosen("- [x] Done /", BlockItem::Numbers), "1. Done |");
    assert_eq!(chosen("3. Third /", BlockItem::Checklist), "- [ ] Third |");
    assert_eq!(chosen("> Quoted /", BlockItem::Text), "> Quoted |");
    assert_eq!(chosen("  - Nested /", BlockItem::Checklist), "  - [ ] Nested |");
}

#[test]
fn quotes_stay_and_only_the_inner_marker_changes() {
    assert_eq!(chosen("> - item /", BlockItem::Checklist), "> - [ ] item |");
    assert_eq!(chosen("> # Title /", BlockItem::Text), "> Title |");
    assert_eq!(chosen("> > deep /", BlockItem::Heading1), "> > # deep |");
    assert_eq!(chosen("- [ ] # x /", BlockItem::Text), "x |");
    assert_eq!(chosen("> /", BlockItem::Heading1), "> # |");
    assert_eq!(chosen("> said /", BlockItem::Quote), "> said |");
    assert_eq!(chosen("> ls /", BlockItem::Code), "> ```\n> ls |\n> ```");
}

#[test]
fn a_table_cell_offers_only_the_items_that_insert_text() {
    let text = "| a | b |\n| --- | --- |\n| c | d /";
    let trigger = at_end(text).expect("the menu opens in a cell");
    assert!(trigger.in_table);
    let titles: Vec<&str> = items_for(&trigger).iter().map(|i| i.title).collect();
    assert_eq!(titles, ["Today's date", "Link to a note"]);
    let out = apply_item(text, &trigger.range, BlockItem::Date, "today").apply(text);
    assert_eq!(out, "| a | b |\n| --- | --- |\n| c | d today");
    assert!(!at_end("Ideas /").expect("a paragraph").in_table);
    assert_eq!(items_for(&at_end("Ideas /").expect("a paragraph")).len(), SLASH_ITEMS.len());
}

#[test]
fn a_table_on_a_line_with_a_marker_keeps_the_marker_line_text() {
    assert_eq!(chosen("- Times /", BlockItem::Table), format!("- Times\n\n| |{}\n\n", &TABLE[2..]));
}

#[test]
fn a_code_block_puts_fences_round_the_line() {
    assert_eq!(chosen("/", BlockItem::Code), "```\n|\n```");
    assert_eq!(chosen("Intro\n\nls -la /", BlockItem::Code), "Intro\n\n```\nls -la |\n```");
    assert_eq!(chosen("Intro\nls /", BlockItem::Code), "Intro\n\n```\nls |\n```");
    assert_eq!(chosen("- item /", BlockItem::Code), "```\nitem |\n```");
}

#[test]
fn a_divider_sits_between_blank_lines() {
    assert_eq!(chosen("/", BlockItem::Divider), "---\n\n|");
    assert_eq!(chosen("Above\n/", BlockItem::Divider), "Above\n\n---\n\n|");
    assert_eq!(chosen("Above\n\n/", BlockItem::Divider), "Above\n\n---\n\n|");
    assert_eq!(chosen("Before /", BlockItem::Divider), "Before\n\n---\n\n|");
    assert_eq!(chosen("- item /", BlockItem::Divider), "- item\n\n---\n\n|");
    let blocks = parse(&choose("Above\n/", BlockItem::Divider).0);
    assert!(blocks.iter().any(|b| b.kind == BlockKind::Rule));
}

#[test]
fn a_table_has_a_header_and_two_rows_of_three_cells() {
    let (out, at) = choose("/", BlockItem::Table);
    assert_eq!(out, format!("{TABLE}\n\n"));
    assert_eq!(at, 2);
    let (times, times_at) = choose("Times /", BlockItem::Table);
    assert_eq!(times, format!("Times\n\n{TABLE}\n\n"));
    assert_eq!(times_at, "Times\n\n| ".len());
    let blocks = parse(&out);
    let table = blocks.iter().find(|b| b.kind == BlockKind::Table).expect("a table");
    let mut rows = 0;
    table.walk(&mut |b| rows += usize::from(b.kind == BlockKind::TableRow));
    assert_eq!(rows, 3);
}

#[test]
fn todays_date_and_the_link_item_insert_text() {
    assert_eq!(chosen("Due /", BlockItem::Date), "Due December 22, 2026|");
    let (out, at) = choose("See /lin", BlockItem::Link);
    assert_eq!(caret_marked(&out, at), "See [[|");
    assert_eq!(at_end(&out).map(|t| t.kind), Some(TriggerKind::Link));
}

#[test]
fn the_long_date_spells_the_month() {
    let dates = Dates::new(&en_us(), zone("America/Los_Angeles"));
    let ms = jiff::civil::date(2026, 12, 22).at(12, 0, 0, 0).to_zoned_datetime(zone("America/Los_Angeles")).expect("a time").timestamp().as_millisecond();
    assert_eq!(dates.format_date(DateStyle::LongDate, ms), "December 22, 2026");
}

#[test]
fn every_edit_keeps_the_text_outside_the_line() {
    for item in SLASH_ITEMS.iter().map(|i| i.item) {
        let text = "Keep me\n\nThe line /\n\nAnd me";
        let caret = text.find('/').map_or(0, |i| i + 1);
        let trigger = detect_trigger(text, &parse(text), &(caret..caret)).expect("the menu opens");
        let out = apply_item(text, &trigger.range, item, "today").apply(text);
        assert!(out.starts_with("Keep me\n"), "{item:?}: {out:?}");
        assert!(out.ends_with("And me"), "{item:?}: {out:?}");
        assert!(!out.contains('/'), "{item:?}: {out:?}");
    }
}

fn note(id: &str, title: &str) -> PickerNote {
    PickerNote { id: id.to_owned(), title: title.to_owned(), updated_at: 0, locked: false, trashed: false }
}

#[test]
fn the_picker_skips_the_current_and_trashed_notes_and_keeps_eight() {
    let mut notes: Vec<PickerNote> = (0..12).map(|i| note(&format!("n{i}"), &format!("Garden {i}"))).collect();
    notes[3].trashed = true;
    let shown: Vec<&str> = picker_notes(&notes, "", Some("n0")).iter().map(|n| n.id.as_str()).collect();
    assert_eq!(shown, ["n1", "n2", "n4", "n5", "n6", "n7", "n8", "n9"]);
    let found = picker_notes(&notes, "garden", Some("n0"));
    assert_eq!(found.len(), PICKER_LIMIT);
    assert!(found.iter().all(|n| n.id != "n0" && n.id != "n3"));
    let few = vec![note("a", "Groceries"), note("b", "Garden plan"), note("c", "Reading")];
    let groceries: Vec<&str> = picker_notes(&few, "gro", None).iter().map(|n| n.title.as_str()).collect();
    assert_eq!(groceries, ["Groceries"]);
}

#[test]
fn the_new_note_row_needs_a_query() {
    assert_eq!(new_note_query("  "), None);
    assert_eq!(new_note_query(" gro "), Some("gro"));
}

#[test]
fn vault_notes_get_wiki_links_and_app_notes_markdown_links() {
    assert_eq!(note_link("Garden plan", "id-1", Some("projects/Garden plan")), "[[projects/Garden plan]] ");
    assert_eq!(note_link("Groceries", "id-2", None), "[Groceries](note://id-2) ");
    assert_eq!(note_link("a [b]_c", "id-3", None), "[a \\[b\\]\\_c](note://id-3) ");
    assert_eq!(escape_link_text("`*\\~[]_ plain"), "\\`\\*\\\\\\~\\[\\]\\_ plain");
}

#[test]
fn a_link_replaces_the_typed_trigger() {
    let text = "See [[gro";
    let trigger = at_end(text).expect("the picker opens");
    let edit = link_edit(&trigger.range, &note_link("Groceries", "g", None));
    assert_eq!(caret_marked(&edit.apply(text), edit.selection.start), "See [Groceries](note://g) |");
}

proptest! {
    #![proptest_config(Config { cases: 400, rng_seed: RngSeed::Fixed(0x2026_1222), failure_persistence: None, ..Config::default() })]

    #[test]
    fn a_trigger_always_ends_at_the_caret_and_starts_with_its_mark(text in "[a-z /\\[\\]`#>\n-]{0,40}") {
        if let Some(t) = at_end(&text) {
            prop_assert_eq!(t.range.end, text.len());
            let typed = &text[t.range.clone()];
            match t.kind {
                TriggerKind::Slash => prop_assert_eq!(typed, format!("/{}", t.query)),
                TriggerKind::Link => prop_assert_eq!(typed, format!("[[{}", t.query)),
            }
        }
    }

    #[test]
    fn every_item_removes_the_typed_query_and_keeps_the_caret_in_the_text(before in "[a-z ]{0,12}", query in "[a-z]{0,6}", item in prop::sample::select(SLASH_ITEMS.iter().map(|i| i.item).collect::<Vec<_>>())) {
        let text = format!("Above\n\n{before} /{query}");
        if let Some(t) = at_end(&text) {
            let edit = apply_item(&text, &t.range, item, "today");
            let out = edit.apply(&text);
            prop_assert!(edit.selection.end <= out.len());
            prop_assert!(out.starts_with("Above\n"));
            prop_assert!(!out.contains('/'), "{:?} left the slash in {:?}", item, out);
        }
    }
}

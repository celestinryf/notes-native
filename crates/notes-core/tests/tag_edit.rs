use std::ops::Range;

use notes_core::markdown::parse_with_tags;
use notes_core::tag_edit::{Format, toggle};
use notes_core::themes::TEXT_COLORS;
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use serde_json::Value;

fn marked(text: &str) -> (String, Range<usize>) {
    let start = text.find('‹').expect("a start");
    let without = text.replacen('‹', "", 1);
    let end = without.find('›').expect("an end");
    (without.replacen('›', "", 1), start..end)
}

fn show(text: &str, selection: &Range<usize>) -> String {
    format!("{}‹{}›{}", &text[..selection.start], &text[selection.clone()], &text[selection.end..])
}

fn run(input: &str, format: Format) -> Option<String> {
    let (text, selection) = marked(input);
    let edit = toggle(&text, &parse_with_tags(&text), &selection, &format)?;
    Some(show(&edit.apply(&text), &edit.selection))
}

fn check(format: Format, cases: &[(&str, &str)]) {
    for (input, want) in cases {
        assert_eq!(run(input, format).as_deref(), Some(*want), "{input:?}");
    }
}

fn red() -> Format {
    Format::Color(TEXT_COLORS[0])
}

fn blue() -> Format {
    Format::Color(TEXT_COLORS[3])
}

#[test]
fn a_command_wraps_the_selected_text_and_the_same_command_takes_the_tags_away() {
    check(
        Format::Underline,
        &[
            ("one ‹two› three", "one <u>‹two›</u> three"),
            ("one <u>‹two›</u> three", "one ‹two› three"),
            ("one ‹<u>two</u>› three", "one ‹two› three"),
            ("one‹ two ›three", "one <u>‹two›</u> three"),
            ("# A ‹title›", "# A <u>‹title›</u>"),
            ("‹first\nsecond›", "<u>‹first\nsecond›</u>"),
        ],
    );
    check(Format::Highlight, &[("‹é›", "<mark>‹é›</mark>"), ("<mark>‹é›</mark>", "‹é›")]);
    check(red(), &[("a ‹b›", "a <span style=\"color:#c62828\">‹b›</span>"), ("a <span style=\"color: rgb(198, 40, 40)\">‹b›</span>", "a ‹b›")]);
}

#[test]
fn a_selection_over_other_formatting_keeps_it_and_splits_only_where_it_must() {
    check(
        Format::Underline,
        &[
            ("‹a **b** c›", "<u>‹a **b** c›</u>"),
            ("a **‹b›** c", "a <u>‹**b**›</u> c"),
            ("a **b‹c** d›", "a **b<u>‹c</u>** <u>d›</u>"),
            ("a**b‹c›**d", "a<u>‹**bc**›</u>d"),
            ("‹a \\›* b", "<u>‹a \\*›</u> b"),
            ("x `co‹de` y›", "x <u>‹`code` y›</u>"),
            ("a ![al‹t](p.png) b›", "a <u>‹![alt](p.png) b›</u>"),
            ("[[No‹te]] b›", "<u>‹[[Note]] b›</u>"),
        ],
    );
}

#[test]
fn half_a_link_is_formatted_inside_its_label() {
    check(
        Format::Highlight,
        &[
            ("see [te‹xt](url) af›ter", "see [te<mark>‹xt</mark>](url) <mark>af›</mark>ter"),
            ("‹see [te›xt](url)", "<mark>‹see</mark> [<mark>te›</mark>xt](url)"),
            ("‹[text](url)›", "<mark>‹[text](url)›</mark>"),
        ],
    );
    assert_eq!(run("[text](u‹r›l) x", Format::Highlight), Some("<mark>‹[text](url)›</mark> x".to_owned()), "a selection inside an address takes the whole link");
}

#[test]
fn every_list_item_paragraph_and_cell_gets_its_own_tags() {
    check(
        Format::Underline,
        &[
            ("- ‹one\n- two›\n- three", "- <u>‹one</u>\n- <u>two›</u>\n- three"),
            ("- <u>‹one</u>\n- <u>two›</u>", "- ‹one\n- two›"),
            ("‹one\n\ntwo›", "<u>‹one</u>\n\n<u>two›</u>"),
            ("- [ ] ‹one\n- [x] two›", "- [ ] <u>‹one</u>\n- [x] <u>two›</u>"),
            ("> ‹a\n> b›", "> <u>‹a\n> b›</u>"),
            ("| ‹a | b› |\n|---|---|\n| c | d |", "| <u>‹a</u> | <u>b›</u> |\n|---|---|\n| c | d |"),
            ("‹a\n\n```\ncode\n```\n\nb›", "<u>‹a</u>\n\n```\ncode\n```\n\n<u>b›</u>"),
        ],
    );
}

#[test]
fn a_part_of_formatted_text_can_lose_it_and_get_it_back() {
    check(
        Format::Underline,
        &[
            ("<u>a‹b›c</u>", "<u>a</u>‹b›<u>c</u>"),
            ("<u>a</u>‹b›<u>c</u>", "<u>a‹b›c</u>"),
            ("<u>a</u> ‹b› c", "<u>a</u> <u>‹b›</u> c"),
            ("‹<u>a</u> b›", "<u>‹a b›</u>"),
            ("<u><u>‹a›</u></u>", "‹a›"),
            ("<U>a ‹b›</U>", "<U>a</U> ‹b›"),
        ],
    );
    assert_eq!(run("<u>a **b‹c** d›</u>", Format::Underline).as_deref(), Some("<u>a</u> **<u>b</u>‹c** d›"));
}

#[test]
fn a_new_colour_replaces_the_old_one_and_a_highlight_is_left_alone() {
    let (red_open, blue_open) = (red().tags().0, blue().tags().0);
    assert_eq!(run(&format!("{red_open}‹ab›</span>"), blue()), Some(format!("{blue_open}‹ab›</span>")));
    assert_eq!(run(&format!("{red_open}a‹b›</span>"), blue()), Some(format!("{red_open}a{blue_open}‹b›</span></span>")));
    assert_eq!(run(&format!("{red_open}a{blue_open}‹b›</span></span>"), blue()), Some(format!("{red_open}a‹b›</span>")));
    assert_eq!(run("<mark>‹ab›</mark>", red()), Some(format!("{red_open}‹<mark>ab</mark>›</span>")));
    let both = "<span style=\"color:#c62828;background-color:#ff0\">‹ab›</span>";
    assert_eq!(run(both, red()), Some(format!("{red_open}‹<span style=\"color:#c62828;background-color:#ff0\">ab</span>›</span>")), "a span with two colours is not taken apart");
}

#[test]
fn at_a_bare_caret_the_tags_open_around_it_and_close_again() {
    check(
        Format::Underline,
        &[
            ("a ‹›", "a <u>‹›</u>"),
            ("a <u>‹›</u>", "a ‹›"),
            ("‹›", "<u>‹›</u>"),
            ("a\n\n‹›\n\nb", "a\n\n<u>‹›</u>\n\nb"),
            ("a <u>on‹›e</u> b", "a on‹›e b"),
            ("a <u></u>‹› b", "a <u></u><u>‹›</u> b"),
            ("[a]\n\n‹›\n\n[a]: http://x", "[a]\n\n<u>‹›</u>\n\n[a]: http://x"),
            ("---\ntitle: x\n---\n\n‹›", "---\ntitle: x\n---\n\n<u>‹›</u>"),
            ("- ‹›", "- <u>‹›</u>"),
        ],
    );
}

#[test]
fn a_bare_caret_never_breaks_the_properties_a_link_target_or_the_line_it_is_on() {
    for input in [
        "‹›---\ntitle: x\ntags: [a]\n---\n\nbody",
        "---\nti‹›tle: x\n---\n\nbody",
        "---\n‹›title: x\n---\nbody",
        "---\ntitle: x\n‹›\n---\nbody",
        "---\ntitle: x\n‹›---\nbody",
        "[a]\n\n‹›[a]: http://x",
        "<u>- a‹›b</u>",
        "<u># a‹›b</u>",
        "<u>‹›</u># a",
        "a\n‹›# \nb",
    ] {
        for format in [Format::Underline, Format::Highlight, red()] {
            if format == Format::Underline || !input.contains("<u>") {
                assert_eq!(run(input, format), None, "{input:?} {format:?}");
            }
        }
    }
}

#[test]
fn code_formulas_and_raw_html_take_no_formatting() {
    for input in [
        "```\nco‹de›\n```",
        "    co‹de›",
        "$$\nx‹y›\n$$",
        "<div>\na‹b›c\n</div>",
        "```\nco‹›de\n```",
        "`co‹›de`",
        "[a](b‹›c)",
        "*‹›*a**",
        "---‹›",
        "| a |\n|--‹›-|\n| b |",
        "a‹ ›b",
        "\\‹›*a",
    ] {
        assert_eq!(run(input, Format::Underline), None, "{input:?}");
    }
}

#[test]
fn notes_app_opens_what_the_commands_write_as_source_and_saves_it_unchanged() {
    let fixture: Value = serde_json::from_str(include_str!("fixtures/tags.json")).expect("the fixture is JSON");
    let text = |case: &Value, key: &str| case[key].as_str().unwrap_or_default().to_owned();
    let commands = fixture["commands"].as_array().expect("commands");
    assert!(commands.len() > 8);
    for case in commands {
        let (before, selected) = (text(case, "text"), text(case, "selected"));
        let start = before.find(&selected).expect("the selection is in the text");
        let format = match text(case, "format").as_str() {
            "underline" => Format::Underline,
            "highlight" => Format::Highlight,
            id => Format::Color(*TEXT_COLORS.iter().find(|c| c.id == id).expect("a colour name")),
        };
        let edit = toggle(&before, &parse_with_tags(&before), &(start..start + selected.len()), &format).expect("an edit");
        let wrote = edit.apply(&before);
        assert_eq!(wrote, text(case, "note"), "what the port writes is what notes-app was given");
    }
    for case in commands.iter().chain(fixture["drawn"].as_array().expect("drawn")) {
        assert_eq!(text(case, "saved"), text(case, "note"));
        assert_eq!(text(case, "opensAs"), "source", "notes-app's rendered view would drop the tags, so it keeps such a note in its source view: {case}");
    }
}

const PIECES: [&str; 34] = [
    "word",
    "two words",
    " ",
    " ",
    "é🙂",
    "**bold**",
    "**",
    "*em*",
    "_",
    "~~s~~",
    "`code`",
    "[link](url)",
    "[a **b** c](u \"t\")",
    "[[Note|label]]",
    "![[p.png]]",
    "$x$",
    "\\*",
    "\\\n",
    "\n",
    "\n\n",
    "\n# ",
    "\n> ",
    "\n- ",
    "\n1. ",
    "\n- [ ] ",
    "\n```\nx\n```\n",
    "\n| a | b |\n|---|---|\n| 1 | 2 |\n",
    "<b>b</b>",
    "<sub>2</sub>",
    "<kbd>",
    "<br>",
    "&amp;",
    "<https://a.b>",
    "\n<div>\nraw\n</div>\n",
];

proptest! {
    #![proptest_config(Config { cases: 6000, rng_seed: RngSeed::Fixed(20261228), ..Config::default() })]
    #[test]
    fn a_command_twice_gives_the_old_text(parts in prop::collection::vec(0..PIECES.len(), 1..14), from in 0usize..1000, to in 0usize..1000, which in 0usize..4) {
        let text: String = parts.iter().map(|&i| PIECES[i]).collect();
        let place = |pick: usize| (0..=pick % (text.len() + 1)).rev().find(|&at| text.is_char_boundary(at)).unwrap_or(0);
        let selection = place(from).min(place(to))..place(from).max(place(to));
        let format = [Format::Underline, Format::Highlight, red(), blue()][which];
        if let Some(edit) = toggle(&text, &parse_with_tags(&text), &selection, &format) {
            let once = edit.apply(&text);
            prop_assert_ne!(&once, &text);
            let back = toggle(&once, &parse_with_tags(&once), &edit.selection, &format);
            prop_assert!(back.is_some(), "{:?} from {:?} {:?} does not go back", once, text, selection);
            if let Some(back) = back {
                prop_assert_eq!(back.apply(&once), text.clone(), "by way of {:?}, from {:?}", once, selection);
            }
        }
    }
}

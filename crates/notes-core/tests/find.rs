use notes_core::find::{FindOptions, MAX_QUERY_UNITS, Replaced, find_offsets, find_ranges, is_query_text, match_after, match_before, match_from, replace_ranges};
use notes_core::js::{compile, len16};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed};
use serde::Deserialize;
use std::ops::Range;
use std::time::{Duration, Instant};

const PLAIN: FindOptions = FindOptions { match_case: false, whole_word: false };
const CASE: FindOptions = FindOptions { match_case: true, whole_word: false };
const WORD: FindOptions = FindOptions { match_case: false, whole_word: true };
const CASE_AND_WORD: FindOptions = FindOptions { match_case: true, whole_word: true };
const ALL_OPTIONS: [FindOptions; 4] = [PLAIN, CASE, WORD, CASE_AND_WORD];

const LETTERS_THE_RUST_TABLES_KNOW: &str = r"^\p{Age=16.0}+$";

const PIECES: &[&str] = &[
    "a", "A", "b", "B", "aa", "ab", "k", "K", "\u{212a}", "s", "ſ", "ß", "ẞ", "é", "É", "e\u{301}", "\u{301}", "σ", "ς", "Σ", "ι", "\u{345}", "i", "I", "İ", "ı", "😀", "👍🏽", "日",
    "本", "_", "1", "²", "ⅷ", "Ⅷ", "Ⓐ", " ", " ", "\n", "\r\n", ".", "*", "$1", "\\", "(", ")", "[", "]", "+", "-",
];

#[derive(Deserialize)]
struct Case {
    text: String,
    query: String,
    slice: String,
    offsets: [Vec<usize>; 4],
    same: [bool; 4],
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fixture {
    source: String,
    case_groups: Vec<String>,
    cases: Vec<Case>,
}

fn fixture() -> Fixture {
    serde_json::from_str(include_str!("fixtures/find.json")).expect("the find fixture parses")
}

fn config() -> Config {
    Config { cases: 400, rng_seed: RngSeed::Fixed(0x2026_1228), failure_persistence: None, ..Config::default() }
}

fn pieces(most: usize) -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(PIECES), 0..=most).prop_map(|parts| parts.concat())
}

fn options() -> impl Strategy<Value = FindOptions> {
    prop::sample::select(&ALL_OPTIONS[..])
}

fn text_and_query() -> impl Strategy<Value = (String, String)> {
    let cut = (pieces(40), any::<prop::sample::Index>(), 1..5_usize).prop_map(|(text, from, len)| {
        let chars: Vec<char> = text.chars().collect();
        let query = if chars.is_empty() { String::new() } else { chars[from.index(chars.len())..].iter().take(len).collect() };
        (text, query)
    });
    prop_oneof![3 => cut, 1 => (pieces(40), pieces(3))]
}

fn slow_search(text: &str, query: &str, options: FindOptions) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    let flags = if options.match_case { "u" } else { "iu" };
    let here = regex::RegexBuilder::new(&format!("^{}", regex::escape(query))).case_insensitive(!options.match_case).build().expect("an escaped query compiles");
    let starts_with_word = compile(r"^[\p{L}\p{N}_]", "u").is_match(query);
    let ends_with_word = compile(r"[\p{L}\p{N}_]$", "u").is_match(query);
    let word_ends = compile(r"[\p{L}\p{N}_]$", flags);
    let word_starts = compile(r"^[\p{L}\p{N}_]", flags);
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let hit = here
            .find(&text[at..])
            .map(|m| at..at + m.end())
            .filter(|r| !options.whole_word || !(starts_with_word && word_ends.is_match(&text[..r.start]) || ends_with_word && word_starts.is_match(&text[r.end..])));
        at = hit.as_ref().map_or(at + c.len_utf8(), |r| r.end);
        found.extend(hit);
    }
    found
}

fn quickest(run: impl Fn()) -> Duration {
    let started = Instant::now();
    run();
    started.elapsed()
}

fn assert_grows_less_than(limit: u32, small: impl Fn(), large: impl Fn(), what: &str) {
    let (mut least_small, mut least_large) = (Duration::MAX, Duration::MAX);
    for _ in 0..10 {
        least_small = least_small.min(quickest(&small));
        least_large = least_large.min(quickest(&large));
        if least_large < least_small * limit {
            return;
        }
    }
    panic!("{what}: {least_small:?} grew to {least_large:?}, {limit} times or more");
}

#[test]
fn find_offsets_finds_every_occurrence_case_insensitively_measured_on_the_original_text() {
    assert_eq!(find_offsets("Cat cat CAT", "cat", PLAIN), [0, 4, 8]);
    assert_eq!(find_offsets("aaa", "aa", PLAIN), [0]);
    assert_eq!(find_offsets("İstanbul istanbul", "istanbul", PLAIN), [9]);
}

#[test]
fn find_offsets_treats_regex_characters_in_the_query_as_text() {
    assert_eq!(find_offsets("1+1=2 and 1+1", "1+1", PLAIN), [0, 10]);
    assert_eq!(find_offsets("a.c abc", "a.c", PLAIN), [0]);
    assert_eq!(find_offsets("[x] (y)", "[x]", PLAIN), [0]);
}

#[test]
fn find_offsets_with_an_empty_query_or_no_match() {
    assert!(find_offsets("anything", "", PLAIN).is_empty());
    assert!(find_offsets("", "x", PLAIN).is_empty());
    assert!(find_offsets("abc", "z", PLAIN).is_empty());
}

#[test]
fn match_case_keeps_only_the_exact_case() {
    assert_eq!(find_offsets("Cat cat CAT", "cat", CASE), [4]);
    assert_eq!(find_offsets("Cat cat CAT", "CAT", CASE), [8]);
    assert_eq!(find_offsets("Cat cat CAT", "cat", PLAIN), [0, 4, 8]);
}

#[test]
fn whole_word_needs_a_non_word_character_or_an_edge_on_both_sides_with_letters_of_any_script_counting_as_word_characters() {
    assert_eq!(find_offsets("cat cats concat cat.", "cat", WORD), [0, 16]);
    assert_eq!(find_offsets("café cafés", "café", WORD), [0]);
    assert_eq!(find_offsets("caf café", "caf", WORD), [0]);
    assert_eq!(find_offsets("x_cat cat cat2", "cat", WORD), [6]);
    assert_eq!(find_offsets("(+1) +12", "+1", WORD), [1]);
    assert_eq!(find_offsets("a b ab a b", "a b", WORD), [0, 7]);
    assert_eq!(find_offsets("line\ncat\n", "cat", WORD), [5]);
    assert_eq!(find_offsets("Cat cats cat", "cat", CASE_AND_WORD), [9]);
    assert_eq!(find_offsets("日本 日本語", "日本", WORD), [0]);
}

#[test]
fn whole_word_asks_for_an_edge_only_on_a_side_where_the_query_itself_starts_or_ends_with_a_word_character() {
    assert_eq!(find_offsets("the cat sat", "the ", WORD), [0]);
    assert_eq!(find_offsets("the cat sat", " cat", WORD), [3]);
    assert_eq!(find_offsets("a+1 b +1c", "+1", WORD), [1]);
    assert_eq!(find_offsets("x-ray xray", "-ray", WORD), [1]);
    assert_eq!(find_offsets("a. b.c", ".", WORD), [1, 4]);
    assert!(is_query_text("the ", "the ", WORD));
}

#[test]
fn a_query_too_long_for_a_regular_expression_finds_nothing() {
    let huge = "a".repeat(200_000);
    assert!(find_offsets(&huge, &huge, PLAIN).is_empty());
    assert!(!is_query_text(&huge, &huge, PLAIN));
}

#[test]
fn a_query_is_case_insensitive_by_default_and_a_dot_in_it_is_only_a_dot() {
    assert_eq!(FindOptions::default(), PLAIN);
    assert!(is_query_text("A.B", "a.b", FindOptions::default()));
    assert!(!is_query_text("AxB", "a.b", FindOptions::default()));
    assert!(!is_query_text("A.B", "a.b", CASE));
}

#[test]
fn is_query_text_says_whether_a_slice_really_is_the_query_by_the_same_case_rule_as_find_offsets() {
    assert!(!is_query_text("Cat", "cat", CASE));
    assert!(is_query_text("cat", "cat", CASE_AND_WORD));
    assert!(!is_query_text("cat ", "cat", WORD));
    assert!(is_query_text("CAT", "cat", PLAIN));
    assert!(!is_query_text("cats", "cat", PLAIN));
    assert!(is_query_text("a.c", "a.c", PLAIN));
    assert!(!is_query_text("abc", "a.c", PLAIN));
    assert!(is_query_text("", "", PLAIN));
}

#[test]
fn every_seeded_search_gives_the_same_offsets_as_notes_app() {
    let fixture = fixture();
    assert_eq!(fixture.source.len(), 40);
    assert_eq!(fixture.cases.len(), 2400);
    for case in &fixture.cases {
        for (nth, options) in ALL_OPTIONS.into_iter().enumerate() {
            assert_eq!(find_offsets(&case.text, &case.query, options), case.offsets[nth], "{:?} in {:?} with {options:?}", case.query, case.text);
            assert_eq!(is_query_text(&case.slice, &case.query, options), case.same[nth], "{:?} is {:?} with {options:?}", case.slice, case.query);
        }
    }
}

#[test]
fn letters_that_differ_only_in_case_are_the_same_groups_as_in_notes_app() {
    let known = regex::Regex::new(LETTERS_THE_RUST_TABLES_KNOW).expect("the age pattern compiles");
    let groups: Vec<String> = fixture().case_groups.into_iter().filter(|g| known.is_match(g)).collect();
    assert_eq!(groups.len(), 1497);
    let every_letter = groups.concat();
    for group in &groups {
        for letter in group.chars() {
            let same: String = find_ranges(&every_letter, &letter.to_string(), PLAIN).into_iter().map(|r| &every_letter[r]).collect();
            assert_eq!(same, *group, "the letters that match {letter:?}");
        }
    }
}

#[test]
fn case_folding_is_one_letter_for_one_letter() {
    assert_eq!(find_ranges("\u{212a}elvin kelvin", "k", PLAIN), [0..3, 9..10]);
    assert_eq!(find_ranges("\u{212a}g kg", "KG", PLAIN), [0..4, 5..7]);
    assert!(find_ranges("strasse", "straße", PLAIN).is_empty());
    assert_eq!(find_ranges("STRAẞE", "straße", PLAIN), [Range { start: 0, end: 8 }]);
    assert!(find_ranges("İ", "i", PLAIN).is_empty());
    assert!(find_ranges("I", "ı", PLAIN).is_empty());
}

#[test]
fn a_rejected_place_does_not_hide_a_match_that_overlaps_it() {
    assert_eq!(find_ranges("xa a a", "a a", WORD), [Range { start: 3, end: 6 }]);
    assert_eq!(find_ranges("a a a", "a a", WORD), [Range { start: 0, end: 3 }]);
}

#[test]
fn ranges_are_bytes_and_offsets_are_utf16_units() {
    let text = "é😀 cat 日本 CAT";
    assert_eq!(find_ranges(text, "cat", PLAIN), [7..10, 18..21]);
    assert_eq!(find_offsets(text, "cat", PLAIN), [4, 11]);
}

#[test]
fn the_longest_query_is_measured_in_utf16_units() {
    let longest = "a".repeat(MAX_QUERY_UNITS);
    assert_eq!(find_ranges(&longest, &longest, CASE), [Range { start: 0, end: MAX_QUERY_UNITS }]);
    let too_long = format!("{longest}a");
    assert!(find_ranges(&too_long, &too_long, CASE).is_empty());
    let wide = "😀".repeat(MAX_QUERY_UNITS.div_ceil(2));
    assert!(find_ranges(&wide, &wide, CASE).is_empty());
}

#[test]
fn a_long_query_with_letters_is_found_where_the_javascript_engine_gives_up_without_match_case() {
    let long = "a".repeat(20_000);
    assert_eq!(find_ranges(&long, &long.to_uppercase(), PLAIN), [Range { start: 0, end: 20_000 }]);
}

#[test]
fn a_varied_query_past_the_limit_gives_no_match_even_with_match_case_where_the_javascript_engine_searches_it_as_plain_text() {
    let varied: String = (0..10_000).map(|n| format!("{n} ")).collect();
    assert!(varied.len() > MAX_QUERY_UNITS);
    assert!(find_ranges(&varied, &varied, CASE).is_empty());
}

#[test]
fn a_query_of_one_megabyte_gives_no_match() {
    let huge = "ab".repeat(500_000);
    for options in ALL_OPTIONS {
        assert!(find_ranges(&huge, &huge, options).is_empty());
        assert!(!is_query_text(&huge, &huge, options));
    }
}

#[test]
fn a_replacement_is_put_in_as_written() {
    let text = "cat, Cat and cats";
    let ranges = find_ranges(text, "cat", PLAIN);
    for (replacement, expected) in
        [("cat cat", "cat cat, cat cat and cat cats"), ("$1", "$1, $1 and $1s"), ("$&", "$&, $& and $&s"), ("\\n", "\\n, \\n and \\ns"), ("\n", "\n, \n and \ns"), ("", ",  and s")]
    {
        assert_eq!(replace_ranges(text, &ranges, replacement), Replaced { text: expected.to_owned(), count: 3 }, "{replacement:?}");
    }
}

#[test]
fn replacing_one_match_or_none_leaves_the_rest_alone() {
    let text = "日 cat 日 cat 日";
    let ranges = find_ranges(text, "cat", PLAIN);
    assert_eq!(replace_ranges(text, &ranges[1..], "dog"), Replaced { text: "日 cat 日 dog 日".to_owned(), count: 1 });
    assert_eq!(replace_ranges(text, &[], "dog"), Replaced { text: text.to_owned(), count: 0 });
}

#[test]
fn ranges_that_do_not_fit_the_text_are_left_out_of_the_replacement_and_the_count() {
    let past_the_end = 9..12;
    let inside_a_letter = 1..2;
    let overlapping = 4..6;
    let backwards = Range { start: 8, end: 7 };
    let replaced = replace_ranges("é cats", &[inside_a_letter, 3..6, overlapping, backwards, past_the_end], "dog");
    assert_eq!(replaced, Replaced { text: "é dogs".to_owned(), count: 1 });
}

#[test]
fn the_first_match_is_the_one_at_or_after_the_caret_else_the_first_one() {
    let ranges = [2..5, 8..11, 20..23];
    for (caret, active) in [(0, 0), (2, 0), (3, 1), (8, 1), (9, 2), (20, 2), (21, 0), (99, 0)] {
        assert_eq!(match_from(&ranges, caret), Some(active), "caret at {caret}");
    }
    assert_eq!(match_from(&[], 0), None);
}

#[test]
fn stepping_through_the_matches_wraps_around_both_ways() {
    assert_eq!([0, 1, 2].map(|active| match_after(active, 3)), [Some(1), Some(2), Some(0)]);
    assert_eq!([0, 1, 2].map(|active| match_before(active, 3)), [Some(2), Some(0), Some(1)]);
    assert_eq!((match_after(0, 1), match_before(0, 1)), (Some(0), Some(0)));
    assert_eq!((match_after(0, 0), match_before(0, 0)), (None, None));
}

#[test]
fn work_grows_in_step_with_the_text() {
    let overlapping = format!("{}b", "a".repeat(1000));
    for (unit, query) in [("a ", "a"), ("a", "aa"), ("a", overlapping.as_str()), ("日é ", "É")] {
        let text = |bytes: usize| unit.repeat(bytes / unit.len());
        let search = |text: &str| assert!(find_offsets(text, query, WORD).len() <= text.len());
        for bytes in [16_000, 1_000_000] {
            let (one, four) = (text(bytes), text(4 * bytes));
            assert_grows_less_than(8, || search(&one), || search(&four), &format!("{unit:?} searched for {} letters in {bytes} bytes", query.len()));
        }
    }
}

#[test]
fn work_does_not_grow_with_the_query() {
    let text = "a".repeat(1_000_000);
    let query = |len: usize| format!("{}b", "a".repeat(len));
    let (short, long) = (query(100), query(1600));
    let search = |query: &str| assert!(find_ranges(&text, query, PLAIN).is_empty());
    assert_grows_less_than(4, || search(&short), || search(&long), "a query 16 times as long");
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn a_search_finds_what_a_slow_search_finds((text, query) in text_and_query(), options in options()) {
        prop_assert_eq!(find_ranges(&text, &query, options), slow_search(&text, &query, options));
    }

    #[test]
    fn every_range_is_the_query_and_they_are_in_order_without_overlap((text, query) in text_and_query(), options in options()) {
        let ranges = find_ranges(&text, &query, options);
        for range in &ranges {
            prop_assert!(is_query_text(&text[range.clone()], &query, options), "{:?}", &text[range.clone()]);
        }
        prop_assert!(ranges.windows(2).all(|pair| pair[0].end <= pair[1].start), "{:?}", ranges);
    }

    #[test]
    fn offsets_are_the_ranges_measured_in_utf16_units((text, query) in text_and_query(), options in options()) {
        let measured: Vec<usize> = find_ranges(&text, &query, options).iter().map(|r| len16(&text[..r.start])).collect();
        prop_assert_eq!(find_offsets(&text, &query, options), measured);
    }

    #[test]
    fn replacing_with_the_query_itself_in_match_case_mode_gives_the_same_text((text, query) in text_and_query(), whole_word in any::<bool>()) {
        let ranges = find_ranges(&text, &query, FindOptions { match_case: true, whole_word });
        prop_assert_eq!(replace_ranges(&text, &ranges, &query), Replaced { count: ranges.len(), text });
    }

    #[test]
    fn a_step_forward_and_a_step_back_end_where_they_began(count in 1..50_usize, active in any::<prop::sample::Index>()) {
        let active = active.index(count);
        prop_assert_eq!(match_after(active, count).and_then(|next| match_before(next, count)), Some(active));
    }
}

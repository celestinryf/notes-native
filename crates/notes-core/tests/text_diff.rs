use notes_core::js::len16;
use notes_core::text_diff::{
    DiffCounts, DiffKind, DiffSegment, FoldedSegment, MAX_EDIT_DISTANCE, WORD_TOKEN_LIMIT, diff_counts, diff_summary, diff_text, fold_unchanged, fold_unchanged_with,
};
use proptest::prelude::*;
use serde_json::Value;

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/text-diff.json")).expect("the diff fixture parses")
}

fn joined(segments: &[DiffSegment], kind: DiffKind) -> String {
    segments.iter().filter(|s| s.kind == kind).map(|s| s.text.as_str()).collect()
}

fn rebuilt(segments: &[DiffSegment], side: DiffKind) -> String {
    segments.iter().filter(|s| s.kind == DiffKind::Same || s.kind == side).map(|s| s.text.as_str()).collect()
}

fn round_trips(segments: &[DiffSegment], before: &str, after: &str) {
    assert_eq!(rebuilt(segments, DiffKind::Del), before);
    assert_eq!(rebuilt(segments, DiffKind::Add), after);
}

fn kinds(segments: &[DiffSegment]) -> Vec<DiffKind> {
    segments.iter().map(|s| s.kind).collect()
}

fn same(text: &str) -> DiffSegment {
    DiffSegment { kind: DiffKind::Same, text: text.to_owned() }
}

fn counts(added: usize, removed: usize, places: usize) -> DiffCounts {
    DiffCounts { added, removed, places }
}

fn kind_name(kind: DiffKind) -> &'static str {
    match kind {
        DiffKind::Same => "same",
        DiffKind::Add => "add",
        DiffKind::Del => "del",
    }
}

fn folded_name(segment: &FoldedSegment) -> &'static str {
    match segment {
        FoldedSegment::Diff(s) => kind_name(s.kind),
        FoldedSegment::Fold { .. } => "fold",
    }
}

fn folded_text(segment: &FoldedSegment) -> &str {
    match segment {
        FoldedSegment::Diff(s) => &s.text,
        FoldedSegment::Fold { text, .. } => text,
    }
}

fn fold_lines(folded: &[FoldedSegment]) -> Vec<usize> {
    folded
        .iter()
        .filter_map(|s| match s {
            FoldedSegment::Fold { lines, .. } => Some(*lines),
            FoldedSegment::Diff(_) => None,
        })
        .collect()
}

fn unfolded(folded: &[FoldedSegment]) -> String {
    folded.iter().filter(|s| !matches!(s, FoldedSegment::Diff(DiffSegment { kind: DiffKind::Add, .. }))).map(folded_text).collect()
}

fn numbered(count: usize, stem: &str) -> Vec<String> {
    (0..count).map(|i| format!("{stem}{i}")).collect()
}

#[test]
fn identical_text_is_one_same_segment_and_empty_text_is_no_segment() {
    assert_eq!(diff_text("a b", "a b"), vec![same("a b")]);
    assert_eq!(diff_text("", ""), Vec::new());
}

#[test]
fn an_inserted_word_shows_as_added_a_dropped_word_as_removed_and_both_sides_rebuild() {
    let segs = diff_text("the cat sat", "the black cat sat");
    assert_eq!(joined(&segs, DiffKind::Add), "black ");
    assert_eq!(joined(&segs, DiffKind::Del), "");
    round_trips(&segs, "the cat sat", "the black cat sat");
    let gone = diff_text("the black cat sat", "the cat sat");
    assert_eq!(joined(&gone, DiffKind::Del), "black ");
    assert_eq!(joined(&gone, DiffKind::Add), "");
}

#[test]
fn a_replaced_word_is_a_removal_next_to_an_addition_not_a_rewrite_of_the_line() {
    let segs = diff_text("I like tea.\nSecond line.", "I like coffee.\nSecond line.");
    assert_eq!(kinds(&segs), [DiffKind::Same, DiffKind::Del, DiffKind::Add, DiffKind::Same]);
    assert_eq!(joined(&segs, DiffKind::Del), "tea");
    assert_eq!(joined(&segs, DiffKind::Add), "coffee");
}

#[test]
fn all_added_and_all_removed() {
    assert_eq!(diff_text("", "new text"), vec![DiffSegment { kind: DiffKind::Add, text: "new text".to_owned() }]);
    assert_eq!(diff_text("old text", ""), vec![DiffSegment { kind: DiffKind::Del, text: "old text".to_owned() }]);
}

#[test]
fn a_rewritten_sentence_is_one_replacement_block_not_a_word_by_word_braid() {
    let before = "Budget review stays in February, with the hiring plan folded in.";
    let after = "Budget review moved to the first week of March.";
    let segs = diff_text(before, after);
    assert_eq!(kinds(&segs), [DiffKind::Same, DiffKind::Del, DiffKind::Add, DiffKind::Same]);
    assert_eq!(segs[0].text, "Budget review ");
    assert_eq!(segs[1].text, "stays in February, with the hiring plan folded in");
    assert_eq!(segs[2].text, "moved to the first week of March");
    round_trips(&segs, before, after);
}

#[test]
fn isolated_insertions_stay_separate_instead_of_swallowing_the_words_between_them() {
    let segs = diff_text("Hello world", "Hello, big world!");
    assert_eq!(joined(&segs, DiffKind::Del), "");
    assert_eq!(joined(&segs, DiffKind::Add).chars().filter(|c| !notes_core::js::is_space(*c)).collect::<String>(), ",big!");
    round_trips(&segs, "Hello world", "Hello, big world!");
    assert!(segs.windows(2).all(|w| w[0].kind != w[1].kind));
}

#[test]
fn two_changed_numbers_three_words_apart_stay_separate_and_two_words_apart_they_group() {
    let apart = diff_text("pay 10 on the 3rd and 20 after", "pay 11 on the 3rd and 21 after");
    assert_eq!(apart.iter().filter(|s| s.kind == DiffKind::Del).count(), 2);
    let near = diff_text("pay 10 on 20 after", "pay 11 on 21 after");
    assert_eq!(kinds(&near), [DiffKind::Same, DiffKind::Del, DiffKind::Add, DiffKind::Same]);
    assert_eq!(joined(&near, DiffKind::Del), "10 on 20");
    round_trips(&near, "pay 10 on 20 after", "pay 11 on 21 after");
}

#[test]
fn accented_greek_and_cjk_words_are_whole_tokens_and_count_as_words() {
    let segs = diff_text("Un café très chaud", "Un café très froid");
    assert_eq!(joined(&segs, DiffKind::Del), "chaud");
    assert_eq!(joined(&segs, DiffKind::Add), "froid");
    assert_eq!(diff_counts(&diff_text("καλημέρα κόσμε", "καλησπέρα κόσμε")), counts(1, 1, 1));
    assert_eq!(diff_counts(&diff_text("", "日本語")), counts(1, 0, 1));
}

#[test]
fn unicode_words_and_newlines_survive_the_round_trip() {
    let before = "Ünïcode wörds\n\nand a paragraph.";
    let after = "Ünïcode wörds\n\nand another paragraph.\nPlus one.";
    round_trips(&diff_text(before, after), before, after);
}

#[test]
fn a_text_over_the_word_token_limit_falls_back_to_lines_and_still_rebuilds_both_sides() {
    let lines: Vec<String> = (0..WORD_TOKEN_LIMIT / 4).map(|i| format!("line {i} word")).collect();
    let before = lines.join("\n");
    let changed: Vec<String> = lines.iter().enumerate().map(|(i, l)| if i == 10 { "changed line".to_owned() } else { l.clone() }).collect();
    let after = changed.join("\n") + "\nextra";
    let segs = diff_text(&before, &after);
    round_trips(&segs, &before, &after);
    assert_eq!(joined(&segs, DiffKind::Del), "line 10 word\nline 9999 word");
}

#[test]
fn a_shared_head_and_tail_do_not_count_toward_the_token_limit() {
    let same_words = numbered(WORD_TOKEN_LIMIT, "w").join(" ");
    let segs = diff_text(&format!("{same_words} tea"), &format!("{same_words} coffee"));
    assert_eq!(joined(&segs, DiffKind::Del), "tea");
    assert_eq!(joined(&segs, DiffKind::Add), "coffee");
}

#[test]
fn two_large_unrelated_texts_end_as_one_removal_and_one_addition() {
    let before = numbered(MAX_EDIT_DISTANCE * 3, "old").join(" ");
    let after = numbered(MAX_EDIT_DISTANCE * 3, "new").join(" ");
    let segs = diff_text(&before, &after);
    assert_eq!(kinds(&segs), [DiffKind::Del, DiffKind::Add]);
    round_trips(&segs, &before, &after);
}

#[test]
fn counts_and_summary_are_in_words_and_places() {
    let segs = diff_text("one two three", "one four five six");
    assert_eq!(diff_counts(&segs), counts(3, 2, 1));
    assert_eq!(diff_summary(counts(3, 2, 1)), "3 words added, 2 removed.");
    assert_eq!(diff_summary(counts(1, 0, 1)), "1 word added.");
    assert_eq!(diff_summary(counts(0, 1, 1)), "1 word removed.");
    assert_eq!(diff_summary(counts(0, 0, 0)), "No words differ.");
    assert_eq!(diff_summary(counts(0, 0, 1)), "Only spacing or punctuation differs.");
    assert_eq!(diff_summary(counts(4, 1, 3)), "4 words added, 1 removed, in 3 places. F3 steps through them.");
    assert_eq!(diff_counts(&diff_text("a.", "a!")), counts(0, 0, 1));
    assert_eq!(diff_counts(&diff_text("pay 10 on the 3rd and 20 after", "pay 11 on the 3rd and 21 after")).places, 2);
}

#[test]
fn long_unchanged_runs_fold_keeping_three_lines_of_context_beside_each_change() {
    let lines = numbered(30, "line ");
    let before = lines.join("\n");
    let after = lines.iter().enumerate().map(|(i, l)| if i == 12 { "changed" } else { l.as_str() }).collect::<Vec<_>>().join("\n");
    let folded = fold_unchanged(&diff_text(&before, &after));
    assert_eq!(folded.iter().map(folded_name).collect::<Vec<_>>(), ["fold", "same", "del", "add", "same", "fold"]);
    assert_eq!(fold_lines(&folded), [9, 14]);
    assert_eq!(folded_text(&folded[1]), "line 9\nline 10\nline 11\n");
    assert_eq!(folded_text(&folded[4]), "\nline 13\nline 14\nline 15\n");
    assert_eq!(unfolded(&folded), before);
}

#[test]
fn short_unchanged_runs_do_not_fold_and_a_middle_run_folds_only_past_its_context_plus_four_lines() {
    assert!(fold_lines(&fold_unchanged(&diff_text("a\nb\nc\nd", "a\nb\nc\nx"))).is_empty());
    let nine = numbered(9, "m").join("\n");
    assert!(fold_lines(&fold_unchanged(&diff_text(&format!("x\n{nine}\ny"), &format!("z\n{nine}\nw")))).is_empty());
    let ten = numbered(10, "m").join("\n");
    assert_eq!(fold_lines(&fold_unchanged(&diff_text(&format!("x\n{ten}\ny"), &format!("z\n{ten}\nw")))), [4]);
}

#[test]
fn an_unchanged_first_or_last_run_keeps_no_context_on_its_open_side() {
    let long = numbered(12, "l").join("\n");
    let only_tail = fold_unchanged(&diff_text(&format!("{long}\nold"), &format!("{long}\nnew")));
    assert_eq!(folded_name(&only_tail[0]), "fold");
    assert_eq!(fold_lines(&only_tail[..1]), [9]);
    assert_eq!(folded_text(&only_tail[1]), "l9\nl10\nl11\n");
}

fn segments_json(segments: &[DiffSegment]) -> Value {
    segments.iter().map(|s| serde_json::json!({ "kind": kind_name(s.kind), "text": s.text })).collect()
}

fn folded_json(folded: &[FoldedSegment]) -> Value {
    folded
        .iter()
        .map(|s| match s {
            FoldedSegment::Diff(d) => serde_json::json!({ "kind": kind_name(d.kind), "text": d.text }),
            FoldedSegment::Fold { text, lines } => serde_json::json!({ "kind": "fold", "text": text, "lines": lines }),
        })
        .collect()
}

fn counts_json(c: DiffCounts) -> Value {
    serde_json::json!({ "added": c.added, "removed": c.removed, "places": c.places })
}

fn usize_of(v: &Value) -> usize {
    v.as_u64().and_then(|n| usize::try_from(n).ok()).expect("a count")
}

#[test]
fn every_seeded_pair_matches_notes_app() {
    let fixture = fixture();
    let cases = fixture["cases"].as_array().expect("cases");
    assert_eq!(cases.len(), 400);
    for case in cases {
        let before = case["before"].as_str().expect("before");
        let after = case["after"].as_str().expect("after");
        let segs = diff_text(before, after);
        assert_eq!(segments_json(&segs), case["segments"], "segments for {before:?} -> {after:?}");
        assert_eq!(counts_json(diff_counts(&segs)), case["counts"], "counts for {before:?} -> {after:?}");
        assert_eq!(diff_summary(diff_counts(&segs)), case["summary"].as_str().expect("summary"));
        assert_eq!(folded_json(&fold_unchanged(&segs)), case["folded"], "folds for {before:?} -> {after:?}");
        let with = fold_unchanged_with(&segs, usize_of(&case["context"]), usize_of(&case["minLines"]));
        assert_eq!(folded_json(&with), case["foldedWith"], "custom folds for {before:?} -> {after:?}");
    }
}

fn rebuild(recipe: &Value) -> String {
    let n = usize_of(&recipe["n"]);
    let stem = recipe["stem"].as_str().expect("stem");
    let end = recipe["end"].as_str().expect("end");
    let drop: Vec<usize> = recipe["drop"].as_array().expect("drop").iter().map(usize_of).collect();
    let swap: Vec<(usize, &str)> = recipe["swap"].as_array().expect("swap").iter().map(|s| (usize_of(&s[0]), s[1].as_str().expect("swap text"))).collect();
    let items: Vec<String> =
        (0..n).filter(|i| !drop.contains(i)).map(|i| swap.iter().find(|(at, _)| *at == i).map_or_else(|| format!("{stem}{i}{end}"), |(_, text)| (*text).to_owned())).collect();
    items.join(recipe["sep"].as_str().expect("sep")) + recipe["tail"].as_str().expect("tail")
}

fn brief_matches(name: &str, kind: &str, text: &str, lines: Option<usize>, expected: &Value) {
    assert_eq!(kind, expected["kind"], "{name}");
    assert_eq!(len16(text), usize_of(&expected["length"]), "{name}");
    if let Some(short) = expected["text"].as_str() {
        assert_eq!(text, short, "{name}");
    }
    assert_eq!(lines, expected["lines"].as_u64().and_then(|n| usize::try_from(n).ok()), "{name}");
}

#[test]
fn long_texts_past_each_limit_match_notes_app() {
    let fixture = fixture();
    for case in fixture["long"].as_array().expect("long cases") {
        let name = case["name"].as_str().expect("name");
        let (before, after) = (rebuild(&case["before"]), rebuild(&case["after"]));
        let segs = diff_text(&before, &after);
        round_trips(&segs, &before, &after);
        let expected = case["segments"].as_array().expect("segments");
        assert_eq!(segs.len(), expected.len(), "{name}");
        for (s, e) in segs.iter().zip(expected) {
            brief_matches(name, kind_name(s.kind), &s.text, None, e);
        }
        assert_eq!(counts_json(diff_counts(&segs)), case["counts"], "{name}");
        let folded = fold_unchanged(&segs);
        let expected = case["folded"].as_array().expect("folded");
        assert_eq!(folded.len(), expected.len(), "{name}");
        for (s, e) in folded.iter().zip(expected) {
            let lines = match s {
                FoldedSegment::Fold { lines, .. } => Some(*lines),
                FoldedSegment::Diff(_) => None,
            };
            brief_matches(name, folded_name(s), folded_text(s), lines, e);
        }
    }
}

#[test]
fn a_pair_past_the_edit_distance_takes_the_fallback_shape() {
    let fixture = fixture();
    let long = fixture["long"].as_array().expect("long cases");
    let named = |name: &str| long.iter().find(|c| c["name"] == name).expect("a named long case");
    let at_cap = named("edit distance exactly at the cap");
    let at = diff_text(&rebuild(&at_cap["before"]), &rebuild(&at_cap["after"]));
    assert!(at.iter().filter(|s| s.kind == DiffKind::Del).count() > 1);
    let over = named("edit distance one word over the cap");
    let segs = diff_text(&rebuild(&over["before"]), &rebuild(&over["after"]));
    assert_eq!(kinds(&segs), [DiffKind::Same, DiffKind::Del, DiffKind::Add, DiffKind::Same]);
}

fn text_strategy() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        Just("the".to_owned()),
        Just("cat".to_owned()),
        Just("café".to_owned()),
        Just("日本".to_owned()),
        Just("e\u{301}".to_owned()),
        Just("🎉".to_owned()),
        Just("10".to_owned()),
        Just(" ".to_owned()),
        Just("  ".to_owned()),
        Just("\n".to_owned()),
        Just("\r\n".to_owned()),
        Just("\u{a0}".to_owned()),
        Just(".".to_owned()),
        Just(",".to_owned()),
        Just("_".to_owned()),
    ];
    prop::collection::vec(piece, 0..40).prop_map(|parts| parts.concat())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn the_segments_rebuild_both_texts(before in text_strategy(), after in text_strategy()) {
        let segs = diff_text(&before, &after);
        prop_assert_eq!(rebuilt(&segs, DiffKind::Del), before.clone());
        prop_assert_eq!(rebuilt(&segs, DiffKind::Add), after.clone());
        prop_assert!(segs.iter().all(|s| !s.text.is_empty()));
        prop_assert!(segs.windows(2).all(|w| w[0].kind != w[1].kind));
    }

    #[test]
    fn a_text_against_itself_is_one_same_segment(text in text_strategy()) {
        let segs = diff_text(&text, &text);
        if text.is_empty() {
            prop_assert!(segs.is_empty());
        } else {
            prop_assert_eq!(segs, vec![same(&text)]);
        }
    }

    #[test]
    fn folding_never_changes_the_text_the_segments_rebuild(before in text_strategy(), after in text_strategy(), context in 0usize..5, min_lines in 0usize..6) {
        let segs = diff_text(&before, &after);
        let folded = fold_unchanged_with(&segs, context, min_lines);
        prop_assert_eq!(unfolded(&folded), before.clone());
        let added: String = folded.iter().filter(|s| !matches!(s, FoldedSegment::Diff(DiffSegment { kind: DiffKind::Del, .. }))).map(folded_text).collect();
        prop_assert_eq!(added, after.clone());
        let lines_match = folded.iter().all(|s| match s {
            FoldedSegment::Fold { text, lines } => *lines == text.split_inclusive('\n').count(),
            FoldedSegment::Diff(_) => true,
        });
        prop_assert!(lines_match);
    }
}

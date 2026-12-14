use notes_core::accelerator::{display_accelerator, parse_accelerator};
use notes_core::books::heading_title;
use notes_core::files::{iso_time, safe_filename, size_text};
use notes_core::front_matter::{note_tags, set_note_tags, split_front_matter};
use notes_core::js::{decode_uri_component, encode_uri_component, len16};
use notes_core::links::vault_links;
use notes_core::math::{escape_math_openers, has_math, math_as_text, math_at, math_openers};
use notes_core::panes::Pane;
use notes_core::search::fuzzy_score;
use notes_core::text::{Formulas, count_lines, parse_tag_list, parse_tags, plain_text_from_markdown, snippet, speech_chunks, toggle_task_at, truncate};
use proptest::prelude::*;

#[path = "support/answers.rs"]
mod answers;
use proptest::test_runner::{Config, RngSeed};

const MARKDOWN_PIECES: &[&str] = &[
    "a", "word", "Z", "5", " ", "\t", "\n", "\n\n", "\r\n", "$", "$$", "\\", "`", "```", "~~", "*", "**", "_", "__", "#", "# ", "- ", "1. ", "[ ] ", "[x] ", "> ", "|", "[", "]",
    "(", ")", "[[", "]]", "<b>", "&amp;", "---", ":", "#tag", "é", "😀", "\u{a0}", ".", "!", "?", ",",
];

fn markdown() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(MARKDOWN_PIECES), 0..40).prop_map(|parts| parts.concat())
}

fn without_dollar_escape(s: &str) -> String {
    s.replace("\\$", "$")
}

fn escaped_right_to_left(s: &str) -> String {
    let b = s.as_bytes();
    let mut dollars = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'$' => {
                dollars.push(i);
                i += 1;
            }
            _ => i += 1,
        }
    }
    let mut rest = String::new();
    let mut end = s.len();
    for &dollar in dollars.iter().rev() {
        rest.insert_str(0, &s[dollar..end]);
        end = dollar;
        if math_at(&rest, 0, None).is_some() {
            rest.insert(0, '\\');
        }
    }
    format!("{}{rest}", &s[..end])
}

fn config() -> Config {
    Config { cases: 400, rng_seed: RngSeed::Fixed(0x2026_1214), failure_persistence: None, ..Config::default() }
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn ms_from_iso(iso: &str) -> i64 {
    let n = |range: std::ops::Range<usize>| iso[range].parse::<i64>().expect("digits");
    days_from_civil(n(0..4), n(5..7), n(8..10)) * 86_400_000 + n(11..13) * 3_600_000 + n(14..16) * 60_000 + n(17..19) * 1000 + n(20..23)
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn truncate_keeps_short_text_and_cuts_long_text_to_its_length_with_an_ellipsis(s in "\\PC{0,30}", max in 1_usize..20) {
        let out = truncate(&s, max);
        prop_assert!(out.chars().count() <= max);
        if s.chars().count() <= max {
            prop_assert_eq!(out.as_ref(), s.as_str());
        } else {
            prop_assert!(out.ends_with('…'));
            prop_assert!(s.starts_with(out.trim_end_matches('…')));
        }
    }

    #[test]
    fn parsed_tags_are_lower_case_unique_bare_and_parse_to_themselves(s in "[a-zA-Z#, \\t\\n]{0,40}") {
        let tags = parse_tags(&s);
        for t in &tags {
            prop_assert!(!t.is_empty() && !t.starts_with('#') && !t.contains([',', ' ', '\t', '\n']));
            prop_assert_eq!(t, &t.to_lowercase());
            prop_assert_eq!(tags.iter().filter(|u| *u == t).count(), 1);
        }
        prop_assert_eq!(parse_tag_list(&tags), tags);
    }

    #[test]
    fn toggling_a_task_twice_gives_back_the_note_and_changes_one_line(
        lines in prop::collection::vec(prop::sample::select(&["- [ ] a", "- [x] b", "  * [ ] c", "1. [x] d", "text", "", "-[ ] no"][..]), 0..8),
        index in 0_usize..6,
    ) {
        let body = lines.join("\n");
        let once = toggle_task_at(&body, index);
        prop_assert_eq!(toggle_task_at(&once, index), body.clone());
        let changed = body.split('\n').zip(once.split('\n')).filter(|(a, b)| a != b).count();
        prop_assert!(changed <= 1);
        prop_assert_eq!(once.split('\n').count(), body.split('\n').count());
    }

    #[test]
    fn count_lines_counts_each_non_empty_line_joined_by_any_line_break(lines in prop::collection::vec("[a-z ]{1,5}", 1..8), crlf in any::<bool>(), trailing in any::<bool>()) {
        let nl = if crlf { "\r\n" } else { "\n" };
        let text = format!("{}{}", lines.join(nl), if trailing { nl } else { "" });
        prop_assert_eq!(count_lines(&text), lines.len());
    }

    #[test]
    fn front_matter_and_body_always_rebuild_the_note(s in markdown()) {
        let split = split_front_matter(&s);
        prop_assert_eq!(format!("{}{}", split.front, split.body), s.clone());
        prop_assert!(split.front.is_empty() || split.front.starts_with("---"));
    }

    #[test]
    fn setting_tags_on_a_note_without_any_stores_exactly_those_and_keeps_the_body(
        body in "([a-z][a-z \\n]{0,29})?",
        wanted in prop::collection::vec("[a-z]{1,6}", 0..5),
    ) {
        let out = set_note_tags(&body, &wanted);
        prop_assert_eq!(note_tags(&out), parse_tag_list(&wanted));
        prop_assert_eq!(split_front_matter(&out).body, body.as_str());
        prop_assert_eq!(set_note_tags(&out, &wanted), out.clone());
    }

    #[test]
    fn safe_filenames_hold_no_character_windows_rejects_and_no_trailing_dot(s in "\\PC{0,120}") {
        let out = safe_filename(&s);
        prop_assert!(!out.is_empty());
        prop_assert!(out.chars().count() <= 85);
        prop_assert!(!out.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*']));
        prop_assert!(!out.chars().any(|c| c < ' '));
        prop_assert!(!out.ends_with(['.', ' ']));
    }

    #[test]
    fn the_linear_sweep_escapes_exactly_what_the_right_to_left_pass_does(s in prop_oneof![markdown(), "[$a5 \\\\\\n\\t*]{0,40}"]) {
        prop_assert_eq!(escape_math_openers(&s, None), escaped_right_to_left(&s));
    }

    #[test]
    fn after_escaping_nothing_opens_math_and_only_backslashes_were_added(s in markdown()) {
        let out = escape_math_openers(&s, None);
        prop_assert!(math_openers(&out, None).is_empty(), "{:?} -> {:?}", s, out);
        prop_assert!(!has_math(&out));
        prop_assert!(out.len() >= s.len());
        prop_assert_eq!(without_dollar_escape(&out), without_dollar_escape(&s));
    }

    #[test]
    fn text_without_dollars_has_no_math_and_reads_the_same(s in "[^$]{0,40}") {
        prop_assert_eq!(math_as_text(&s, true), s.clone());
        prop_assert_eq!(math_as_text(&s, false), s.clone());
        prop_assert!(!has_math(&s));
    }

    #[test]
    fn uri_components_decode_back_to_the_text(s in "\\PC{0,30}") {
        let encoded = encode_uri_component(&s);
        prop_assert!(encoded.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.!~*'()%".contains(&b)));
        prop_assert_eq!(decode_uri_component(&encoded), Some(s));
    }

    #[test]
    fn fuzzy_scores_are_never_negative_and_a_prefix_scores_highest(q in "[a-c ]{0,4}", t in "[a-c .-]{0,12}") {
        let score = fuzzy_score(&q, &t);
        prop_assert!(score == 0.0 || score >= 1.0, "{}", score);
        if q.trim().is_empty() {
            prop_assert!((score - 1.0).abs() < f64::EPSILON);
        }
        let prefixed = format!("{}{t}", q.trim());
        let buried = format!("z{prefixed}");
        if !q.trim().is_empty() && !q.trim().contains("  ") {
            prop_assert!(fuzzy_score(&q, &prefixed) >= fuzzy_score(&q, &buried));
        }
    }

    #[test]
    fn a_pane_width_always_lands_inside_its_limits(value in any::<f64>(), list in any::<bool>()) {
        let pane = if list { Pane::List } else { Pane::Sidebar };
        let lim = pane.limits();
        let out = pane.clamp(value);
        prop_assert!((lim.min..=lim.max).contains(&out));
        if !value.is_finite() {
            prop_assert_eq!(out, lim.default);
        }
    }

    #[test]
    fn a_parsed_hotkey_parses_to_itself_and_its_shown_form_parses_back(
        mods in prop::sample::subsequence(vec!["Ctrl", "Alt", "Shift", "CmdOrCtrl", "Option", "Super"], 1..4),
        key in prop::sample::select(&["a", "Z", "5", "F1", "F24", "Space", "num3", "PageUp", "/", "["][..]),
        mac in any::<bool>(),
    ) {
        let raw = format!("{}+{key}", mods.join("+"));
        let parsed = parse_accelerator(&raw, mac);
        prop_assert_eq!(parsed.is_ok(), mods.iter().any(|m| *m != "Shift"));
        if let Ok(value) = parsed {
            prop_assert_eq!(parse_accelerator(&value, mac), Ok(value.clone()));
            let shown = display_accelerator(&value, mac).replace(' ', "");
            let back = parse_accelerator(&shown, mac).map_err(TestCaseError::fail)?;
            prop_assert_eq!(back.rsplit('+').next(), value.rsplit('+').next(), "the key survives showing and reading back");
            prop_assert_eq!(back.split('+').count(), value.split('+').count(), "so does every modifier");
        }
    }

    #[test]
    fn iso_times_read_back_to_the_same_instant_and_sort_like_time(a in 0_i64..253_402_300_799_999, b in 0_i64..253_402_300_799_999) {
        let (ia, ib) = (iso_time(a).expect("in range"), iso_time(b).expect("in range"));
        prop_assert_eq!(ms_from_iso(&ia), a);
        prop_assert_eq!(a.cmp(&b), ia.cmp(&ib));
    }

    #[test]
    fn a_size_reads_within_half_a_unit_of_the_bytes(bytes in 0_u64..(1 << 40)) {
        let text = size_text(bytes);
        let (number, unit) = text.split_once(' ').expect("a number and a unit");
        let unit_bytes = match unit { "B" => 1.0, "KB" => 1024.0, "MB" => 1_048_576.0, other => return Err(TestCaseError::fail(other.to_owned())) };
        let step = if unit == "MB" { 0.1 } else { 1.0 };
        let shown: f64 = number.parse().expect("a number");
        prop_assert!((shown * unit_bytes - bytes as f64).abs() <= step * unit_bytes / 2.0 + 1e-6);
    }

    #[test]
    fn plain_text_is_trimmed_with_unix_breaks_and_no_long_gaps(s in markdown()) {
        let out = plain_text_from_markdown(&s, Formulas::Tex);
        prop_assert!(!out.contains("\r\n") && !out.contains("\n\n\n"));
        prop_assert_eq!(out.trim(), out.as_str());
    }

    #[test]
    fn a_snippet_is_one_line_within_its_length(s in markdown(), max in 1_usize..60) {
        let out = snippet("T", &s, max);
        prop_assert!(out.chars().count() <= max);
        prop_assert!(!out.contains('\n'));
    }

    #[test]
    fn speech_chunks_keep_every_letter_in_order_within_the_limit_and_drop_only_stray_stops(s in markdown(), max in 1_usize..40) {
        let chunks = speech_chunks(&s, max);
        prop_assert!(chunks.iter().all(|c| !c.is_empty() && len16(c) <= max.max(2)));
        let letters = |t: &str| t.chars().filter(|c| !notes_core::js::is_space(*c) && !matches!(c, '.' | '!' | '?')).collect::<String>();
        prop_assert_eq!(letters(&chunks.concat()), letters(&s));
    }

    #[test]
    fn vault_links_are_unique_lower_case_names_and_forward_slash_paths(s in markdown()) {
        let links = vault_links(&s);
        for name in &links.names {
            prop_assert_eq!(name, &name.to_lowercase());
            prop_assert_eq!(links.names.iter().filter(|n| *n == name).count(), 1);
        }
        for path in &links.paths {
            prop_assert!(!path.contains('\\'));
            prop_assert_eq!(links.paths.iter().filter(|p| *p == path).count(), 1);
        }
    }

    #[test]
    fn heading_titles_are_trimmed_single_spaced_text(s in markdown()) {
        let out = heading_title(&s);
        prop_assert_eq!(out.trim(), out.as_str());
        prop_assert!(!out.contains("  ") && !out.contains('\n'));
    }

    #[test]
    fn every_ported_function_answers_any_text_without_crashing(s in prop_oneof![markdown(), "(?s).{0,40}", "[\\u{2028}\\u{2029}\\r\\n$`_*a😀€ ]{0,30}"]) {
        prop_assert_eq!(answers::outputs(&s).len(), 63);
    }
}

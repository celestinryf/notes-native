use notes_core::js::{chunks16, compile, from_units, index_of, is_space, json_string, len16, lines, pattern, prefix16, trim, units, words};

#[test]
fn javascript_whitespace_is_the_set_its_regexes_and_trim_use() {
    for c in ['\t', '\n', '\u{B}', '\u{C}', '\r', ' ', '\u{A0}', '\u{1680}', '\u{2000}', '\u{200A}', '\u{2028}', '\u{2029}', '\u{202F}', '\u{205F}', '\u{3000}', '\u{FEFF}'] {
        assert!(is_space(c), "{c:?}");
        assert!(compile(r"^\s$", "").is_match(&c.to_string()), "{c:?}");
    }
    for c in ['\u{85}', '\u{200B}', 'a', '_'] {
        assert!(!is_space(c), "{c:?}");
        assert!(!compile(r"^\s$", "").is_match(&c.to_string()), "{c:?}");
    }
    assert_eq!(trim("\u{FEFF} x \u{3000}"), "x");
    assert_eq!(trim("\u{85}x"), "\u{85}x");
}

#[test]
fn javascript_dot_stops_at_every_line_terminator() {
    let dot = compile("^.$", "");
    for c in ['\n', '\r', '\u{2028}', '\u{2029}'] {
        assert!(!dot.is_match(&c.to_string()), "{c:?}");
    }
    assert!(dot.is_match("\u{85}"));
    assert!(compile("^[.]$", "").is_match("."), "a dot inside a class is a dot");
    assert!(!compile("^[.]$", "").is_match("a"));
}

#[test]
fn javascript_digit_word_and_boundary_are_ascii_only() {
    assert!(!compile(r"\d", "").is_match("٣"), "an Arabic-Indic three is not a JavaScript digit");
    assert!(!compile(r"\w", "").is_match("é"));
    assert!(compile(r"\W", "").is_match("é"));
    assert!(compile(r"a\b", "").is_match("aé"), "é is not a word character, so a word ends before it");
    assert!(!compile(r"a\B", "").is_match("aé"));
}

#[test]
fn class_characters_that_rust_reads_as_operators_stay_literal() {
    let class = compile(r"^[[\]&&~~-]+$", "");
    assert!(class.is_match("[]&~-"));
    assert!(!class.is_match("a"));
    assert!(compile(r"^[^\s]+$", "").is_match("ab"));
    assert!(!compile(r"^[^\s]+$", "").is_match("a b"));
    assert!(compile(r"^[\s\S]+$", "").is_match("a\n\u{2028}b"));
}

#[test]
fn flags_turn_on_case_folding_and_line_anchors() {
    assert!(compile("^abc$", "i").is_match("ABC"));
    let line_start = compile("^x", "m");
    assert_eq!(line_start.find_iter("x\nx\rx").count(), 3, "a lone carriage return starts a line too");
    assert_eq!(compile("^x", "").find_iter("x\nx").count(), 1);
}

#[test]
fn utf16_helpers_measure_and_cut_like_javascript_strings_without_breaking_characters() {
    assert_eq!(len16("a😀é"), 4);
    assert_eq!(units("a😀").len(), 3);
    assert_eq!(prefix16("ab😀c", 3), "ab");
    assert_eq!(prefix16("ab😀c", 4), "ab😀");
    assert_eq!(prefix16("ab", 99), "ab");
    assert_eq!(chunks16("ab😀cd", 2), vec!["ab", "😀", "cd"]);
    assert_eq!(chunks16("😀", 1), vec!["😀"], "a character wider than the limit is kept whole");
    assert!(chunks16("", 3).is_empty());
    let hay = units("abcabc");
    assert_eq!(index_of(&hay, &units("bc"), 0), Some(1));
    assert_eq!(index_of(&hay, &units("bc"), 2), Some(4));
    assert_eq!(index_of(&hay, &units("bc"), 5), None);
    assert_eq!(index_of(&hay, &units(""), 9), Some(6));
}

#[test]
fn words_and_lines_split_as_javascript_split_does() {
    assert_eq!(words("  a \u{3000} b\n").collect::<Vec<_>>(), vec!["a", "b"]);
    assert_eq!(words("").count(), 0);
    assert_eq!(lines("a\r\nb\nc\r").collect::<Vec<_>>(), vec!["a", "b", "c\r"]);
    assert_eq!(lines("").collect::<Vec<_>>(), vec![""]);
}

#[test]
fn case_insensitive_patterns_fold_ascii_letters_only_unless_marked_unicode() {
    let scheme = compile("^[a-z][a-z0-9+.-]*:", "i");
    assert!(scheme.is_match("HTTP:"));
    assert!(scheme.is_match("Git+SSH:"));
    assert!(!scheme.is_match("ſtp:"), "JavaScript without the u flag never folds a long s to s");
    let kelvin = compile(r"\.(md|markdown)$", "i");
    assert!(kelvin.is_match("a.MarkDown"));
    assert!(!kelvin.is_match("a.mar\u{212A}down"));
    assert!(compile("^s$", "iu").is_match("ſ"), "with the u flag JavaScript folds by Unicode rules");
    assert!(compile("^É$", "iu").is_match("é"));
    let hex = compile("^[0-9a-f]+$", "i");
    assert!(hex.is_match("09afAF"));
    assert!(!hex.is_match("g"));
    assert!(compile("^[^a]$", "i").is_match("b"));
    assert!(!compile("^[^a]$", "i").is_match("A"), "a negated class excludes both cases");
}

#[test]
fn escapes_inside_a_class_keep_their_javascript_meaning() {
    let control = compile(r"^[\u0000-\u001f]$", "");
    assert!(control.is_match("\u{1}"));
    assert!(!control.is_match("-"), "a range written with escapes stays a range");
    assert!(compile(r"^[\x41-\x43]+$", "").is_match("ABC"));
    assert!(compile(r"^[\]\\/-]+$", "").is_match("]\\/-"));
    assert!(compile(r"^[\b]$", "").is_match("\u{8}"), "inside a class \\b is a backspace");
    assert!(compile(r"^[\p{L}_]+$", "u").is_match("héllo_"));
    assert!(compile(r"^[--a]+$", "").is_match("-.0Aa"), "a range from - to a");
}

#[test]
fn a_negated_empty_class_matches_any_character_and_an_empty_class_is_refused() {
    let any = compile("^[^]$", "");
    for c in ["a", "\n", "\u{2028}", "😀"] {
        assert!(any.is_match(c), "{c:?}");
    }
    assert!(std::panic::catch_unwind(|| pattern("a[]b", "")).is_err());
}

#[test]
fn unsupported_flags_and_escapes_are_refused_when_the_pattern_is_built() {
    assert!(std::panic::catch_unwind(|| pattern("a", "g")).is_err());
    assert!(std::panic::catch_unwind(|| pattern("a", "y")).is_err());
    assert!(std::panic::catch_unwind(|| pattern(r"(a)\1", "")).is_err(), "back references are not supported");
    assert!(std::panic::catch_unwind(|| pattern("a", "imu")).is_ok());
    assert!(std::panic::catch_unwind(|| pattern("a\\", "")).is_err(), "a trailing backslash");
    assert!(std::panic::catch_unwind(|| pattern("[abc", "")).is_err(), "a class that never closes");
    assert!(std::panic::catch_unwind(|| pattern(r"\uD800", "")).is_err(), "half a surrogate pair");
    assert!(std::panic::catch_unwind(|| pattern(r"\p{L}", "")).is_err(), "a Unicode property needs the u flag");
    assert!(std::panic::catch_unwind(|| pattern(r"\01", "")).is_err(), "an octal escape");
    assert!(std::panic::catch_unwind(|| pattern("(?<name", "i")).is_err(), "a group name that never closes");
    assert!(std::panic::catch_unwind(|| pattern(r"\p{L", "u")).is_err(), "a Unicode property that never closes");
    assert!(std::panic::catch_unwind(|| pattern("a", "ii")).is_err(), "a repeated flag");
    assert!(std::panic::catch_unwind(|| pattern(r"\u12", "u")).is_err(), "a short escape with the u flag");
    assert!(std::panic::catch_unwind(|| pattern(r"\u{110000}", "u")).is_err(), "past the last character");
    assert!(std::panic::catch_unwind(|| pattern(r"\_", "u")).is_err(), "an identity escape the u flag forbids");
    assert!(std::panic::catch_unwind(|| pattern(r"[\B]", "u")).is_err());
}

#[test]
fn json_strings_read_as_json_parse_reads_them() {
    assert_eq!(json_string(r#""ab\n\t\"\\\/""#).as_deref(), Some("ab\n\t\"\\/"));
    assert_eq!(json_string(r#""😀""#).as_deref(), Some("😀"));
    assert_eq!(json_string(r#""\ud800a""#).as_deref(), Some("\u{FFFD}a"), "half a pair becomes a replacement character");
    assert_eq!(json_string(r#""\udc00\ud800""#).as_deref(), Some("\u{FFFD}\u{FFFD}"));
    assert_eq!(json_string(r#""""#).as_deref(), Some(""));
    for bad in [r#""a\x""#, r#""a"b""#, "\"a\u{1}\"", r#""\u12""#, "plain", r#""a"#] {
        assert_eq!(json_string(bad), None, "{bad}");
    }
}

#[test]
fn group_names_and_class_escapes_keep_their_spelling_under_case_folding() {
    let named = compile("^(?<word>ab)$", "i");
    assert_eq!(named.captures("AB").and_then(|c| c.name("word")).map(|m| m.as_str()), Some("AB"));
    assert!(compile("^(?:a|b)$", "i").is_match("B"));
    assert!(compile(r"^[\B]$", "").is_match("B"), "inside a class \\B is the letter B");
    assert!(compile(r"^\0$", "").is_match("\u{0}"));
    assert!(compile(r"^\u{1F600}$", "u").is_match("😀"), "a code point escape with the u flag");
    assert!(compile(r"^\u{2}$", "").is_match("uu"), "without the u flag it repeats the letter u");
    assert!(compile(r"^[\-a]+$", "u").is_match("-a"), "an escaped dash stays allowed inside a class");
    assert!(compile(r"^\$\/$", "u").is_match("$/"));
}

#[test]
fn utf16_units_turn_back_into_text() {
    assert_eq!(from_units(&units("a😀é")), "a😀é");
    assert_eq!(from_units(&units("😀")[..1]), "\u{FFFD}");
}

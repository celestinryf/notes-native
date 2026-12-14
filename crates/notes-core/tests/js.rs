use notes_core::js::{chunks16, compile, index_of, is_space, len16, lines, prefix16, trim, units, words};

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
    let class = compile(r"^[[\]&&~~--]+$", "");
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

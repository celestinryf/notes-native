use std::ops::Range;

use std::rc::Rc;

use notes_core::spelling::{Prose, line_skips, misspelled, prose_lines, prose_words, utf16_to_utf8};
use proptest::prelude::*;

fn every_word(line: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut start = None;
    for (at, c) in line.char_indices().chain(std::iter::once((line.len(), ' '))) {
        match (c.is_alphanumeric() || c == '\'', start) {
            (true, None) => start = Some(at),
            (false, Some(from)) => {
                found.push(from..at);
                start = None;
            }
            _ => {}
        }
    }
    found
}

fn checked(prose: Prose) -> impl FnMut(&str) -> Option<Rc<[Range<usize>]>> {
    move |line| Some(prose_words(line, prose, every_word(line)).into())
}

fn flagged_as(text: &str, prose: Prose) -> Vec<&str> {
    let (found, complete) = misspelled(text, &prose_lines(text, prose), &mut checked(prose));
    assert!(complete);
    found.into_iter().map(|r| &text[r]).collect()
}

fn flagged(text: &str) -> Vec<&str> {
    flagged_as(text, Prose::Markdown)
}

#[test]
fn every_prose_word_is_reported_in_place() {
    assert_eq!(flagged("Teh quick fox\nsecond line"), vec!["Teh", "quick", "fox", "second", "line"]);
}

#[test]
fn front_matter_is_never_checked() {
    assert_eq!(flagged("---\ntags:\n  - wrok\n---\nbody wrod"), vec!["body", "wrod"]);
}

#[test]
fn fenced_code_and_code_spans_are_never_checked() {
    assert_eq!(flagged("before\n```js\nconst wrod = 1;\n```\nafter `inlne` text"), vec!["before", "after", "text"]);
    assert_eq!(flagged("tilde\n~~~\nnope here\n~~~"), vec!["tilde"]);
    assert_eq!(flagged("open\n```\nnever closed\nstill code"), vec!["open"]);
}

#[test]
fn urls_link_targets_and_wikilink_targets_are_never_checked() {
    assert_eq!(flagged("see https://exmaple.com/pagge now"), vec!["see", "now"]);
    assert_eq!(flagged("see www.exmaple.com now"), vec!["see", "now"]);
    assert_eq!(flagged("a [lnik text](https://x.io/wrod) b"), vec!["a", "lnik", "text", "b"]);
    assert_eq!(flagged("go to [[Wrod Note]] then"), vec!["go", "to", "then"]);
    assert_eq!(flagged("go to [[Wrod Note|shown txet]] then"), vec!["go", "to", "shown", "txet", "then"]);
    assert_eq!(flagged("mail <me@exmaple.com> now"), vec!["mail", "now"]);
}

#[test]
fn ranges_stay_right_after_multi_byte_characters() {
    assert_eq!(flagged("😀 café naïve\n日本 wrod"), vec!["café", "naïve", "日本", "wrod"]);
}

#[test]
fn crlf_lines_lose_their_carriage_return() {
    assert_eq!(prose_lines("one\r\ntwo", Prose::Markdown), vec![0..3, 5..8]);
    assert_eq!(prose_lines("one\r\n\r\ntwo", Prose::Text), vec![0..3, 7..10]);
}

#[test]
fn a_line_the_checker_skips_leaves_the_result_incomplete() {
    let text = "one\ntwo\nthree";
    let mut calls = 0;
    let (found, complete) = misspelled(text, &prose_lines(text, Prose::Markdown), &mut |line| {
        calls += 1;
        if calls == 2 { None } else { Some(every_word(line).into()) }
    });
    assert!(!complete);
    assert_eq!(found, vec![0..3, 8..13]);
}

#[test]
fn text_files_skip_only_urls() {
    let text = "---\nkey: wrod\n---\n`inlne` and https://exmaple.com/x [[lnik]]\n```\ncdoe\n```";
    assert_eq!(flagged_as(text, Prose::Text), vec!["key", "wrod", "inlne", "and", "lnik", "cdoe"]);
}

#[test]
fn many_fences_still_leave_the_lines_between_them() {
    let text = "a\n```\nb\n```\nc\n~~~\nd\n~~~\ne\n".repeat(3);
    let words: Vec<&str> = flagged(&text);
    assert_eq!(words, vec!["a", "c", "e", "a", "c", "e", "a", "c", "e"]);
}

#[test]
fn utf16_ranges_turn_into_byte_ranges() {
    let text = "😀 café x";
    assert_eq!(utf16_to_utf8(text, &[3..7, 8..9]), vec![5..10, 11..12]);
    assert_eq!(utf16_to_utf8(text, &[Range { start: 0, end: 2 }]), vec![Range { start: 0, end: 4 }]);
    assert_eq!(utf16_to_utf8(text, &[Range { start: 8, end: 20 }]), Vec::<Range<usize>>::new());
}

proptest! {
    #[test]
    fn reported_words_are_whole_and_outside_code(text in "[a-zé😀 `\\n\\[\\]()|:/.-]{0,60}") {
        let lines = prose_lines(&text, Prose::Markdown);
        let (found, _) = misspelled(&text, &lines, &mut checked(Prose::Markdown));
        for word in found {
            prop_assert!(text.is_char_boundary(word.start) && text.is_char_boundary(word.end));
            let line = lines.iter().find(|l| l.start <= word.start && word.end <= l.end);
            prop_assert!(line.is_some());
            if let Some(line) = line {
                let skips = line_skips(&text[line.clone()], Prose::Markdown);
                prop_assert!(skips.iter().all(|s| line.start + s.end <= word.start || word.end <= line.start + s.start));
            }
        }
    }
}

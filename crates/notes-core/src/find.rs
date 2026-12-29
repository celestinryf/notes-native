use crate::js::{js_regex, len16};
use regex_syntax::hir::{ClassUnicode, ClassUnicodeRange};
use std::collections::HashMap;
use std::ops::Range;

pub const MAX_QUERY_UNITS: usize = 32_767;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FindOptions {
    pub match_case: bool,
    pub whole_word: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replaced {
    pub text: String,
    pub count: usize,
}

struct Folding {
    ascii: [Option<char>; 128],
    others: HashMap<char, char>,
}

impl Folding {
    fn of(query: &str, match_case: bool) -> Self {
        let mut folding = Self { ascii: [None; 128], others: HashMap::new() };
        for c in query.chars() {
            if folding.get(c).is_some() {
                continue;
            }
            let mut same = ClassUnicode::new([ClassUnicodeRange::new(c, c)]);
            if !match_case {
                same.case_fold_simple();
            }
            for variant in same.ranges().iter().flat_map(|r| r.start()..=r.end()) {
                match folding.ascii.get_mut(variant as usize) {
                    Some(slot) => *slot = Some(c),
                    None => {
                        folding.others.insert(variant, c);
                    }
                }
            }
        }
        folding
    }

    fn get(&self, c: char) -> Option<char> {
        self.ascii.get(c as usize).copied().unwrap_or_else(|| self.others.get(&c).copied())
    }
}

struct Needle {
    folding: Folding,
    letters: Vec<Option<char>>,
    borders: Vec<usize>,
}

impl Needle {
    fn new(query: &str, match_case: bool) -> Self {
        let folding = Folding::of(query, match_case);
        let letters: Vec<Option<char>> = query.chars().map(|c| folding.get(c)).collect();
        let mut needle = Self { folding, borders: vec![0; letters.len()], letters };
        let mut matched = 0;
        for at in 1..needle.letters.len() {
            matched = needle.advance(matched, needle.letters[at]);
            needle.borders[at] = matched;
        }
        needle
    }

    fn advance(&self, mut matched: usize, next: Option<char>) -> usize {
        while matched > 0 && self.letters.get(matched) != Some(&next) {
            matched = self.borders[matched - 1];
        }
        if self.letters.get(matched) == Some(&next) { matched + 1 } else { 0 }
    }

    fn places<'a>(&'a self, text: &'a str) -> impl Iterator<Item = Range<usize>> + 'a {
        let mut starts = text.char_indices().map(|(at, _)| at);
        let mut matched = 0;
        text.char_indices().enumerate().filter_map(move |(nth, (at, c))| {
            matched = self.advance(matched, self.folding.get(c));
            let start = if nth + 1 < self.letters.len() { None } else { starts.next() };
            start.filter(|_| matched == self.letters.len()).map(|start| start..at + c.len_utf8())
        })
    }
}

fn is_word(c: Option<char>, match_case: bool) -> bool {
    let word = if match_case { js_regex!(r"[\p{L}\p{N}_]", "u") } else { js_regex!(r"[\p{L}\p{N}_]", "iu") };
    c.is_some_and(|c| word.is_match(c.encode_utf8(&mut [0; 4])))
}

pub fn find_ranges(text: &str, query: &str, options: FindOptions) -> Vec<Range<usize>> {
    if query.is_empty() || len16(query) > MAX_QUERY_UNITS {
        return Vec::new();
    }
    let edge_before = options.whole_word && is_word(query.chars().next(), true);
    let edge_after = options.whole_word && is_word(query.chars().next_back(), true);
    let mut found: Vec<Range<usize>> = Vec::new();
    for place in Needle::new(query, options.match_case).places(text) {
        let free = found.last().is_none_or(|last| last.end <= place.start);
        if free
            && !(edge_before && is_word(text[..place.start].chars().next_back(), options.match_case))
            && !(edge_after && is_word(text[place.end..].chars().next(), options.match_case))
        {
            found.push(place);
        }
    }
    found
}

pub fn find_offsets(text: &str, query: &str, options: FindOptions) -> Vec<usize> {
    let mut read = 0;
    let mut units = 0;
    let offset = |range: Range<usize>| {
        units += len16(&text[read..range.start]);
        read = range.start;
        units
    };
    find_ranges(text, query, options).into_iter().map(offset).collect()
}

pub fn is_query_text(text: &str, query: &str, options: FindOptions) -> bool {
    if query.is_empty() { text.is_empty() } else { find_ranges(text, query, options) == [Range { start: 0, end: text.len() }] }
}

pub fn replace_ranges(text: &str, ranges: &[Range<usize>], replacement: &str) -> Replaced {
    let mut out = String::with_capacity(text.len());
    let mut end = 0;
    let mut count = 0;
    for range in ranges {
        let Some(between) = text.get(end..range.start).filter(|_| text.get(range.clone()).is_some()) else { continue };
        out.push_str(between);
        out.push_str(replacement);
        end = range.end;
        count += 1;
    }
    out.push_str(&text[end..]);
    Replaced { text: out, count }
}

pub fn match_from(ranges: &[Range<usize>], caret: usize) -> Option<usize> {
    ranges.partition_point(|r| r.start < caret).checked_rem(ranges.len())
}

pub fn match_after(active: usize, count: usize) -> Option<usize> {
    (active + 1).checked_rem(count)
}

pub fn match_before(active: usize, count: usize) -> Option<usize> {
    (active + count).checked_sub(1)?.checked_rem(count)
}

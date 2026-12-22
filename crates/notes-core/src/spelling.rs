use std::ops::Range;
use std::rc::Rc;

use crate::front_matter::read_front_matter;
use crate::js::js_regex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prose {
    Markdown,
    Text,
}

fn merged(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.retain(|r| r.start < r.end);
    ranges.sort_by_key(|r| (r.start, r.end));
    let mut out: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for r in ranges {
        match out.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

fn blocked(text: &str) -> Vec<Range<usize>> {
    let mut blocked = Vec::new();
    if let Some(front) = read_front_matter(text) {
        blocked.push(0..front.length);
    }
    blocked.extend(js_regex!(r"```[\s\S]*?(?:```|$)|~~~[\s\S]*?(?:~~~|$)").find_iter(text).map(|m| m.range()));
    merged(blocked)
}

pub fn prose_lines(text: &str, prose: Prose) -> Vec<Range<usize>> {
    let blocked = match prose {
        Prose::Markdown => blocked(text),
        Prose::Text => Vec::new(),
    };
    let mut lines = Vec::new();
    let mut start = 0;
    let mut next = 0;
    for line in text.split('\n') {
        let end = start + line.strip_suffix('\r').map_or(line.len(), str::len);
        let range = start..end;
        while blocked.get(next).is_some_and(|b| b.end < range.end) {
            next += 1;
        }
        let covered = blocked.get(next).is_some_and(|b| b.start <= range.start && range.end <= b.end);
        if range.start < range.end && !covered {
            lines.push(range);
        }
        start += line.len() + 1;
    }
    lines
}

pub fn line_skips(line: &str, prose: Prose) -> Vec<Range<usize>> {
    let mut skips: Vec<Range<usize>> = js_regex!(r"\b[A-Za-z][A-Za-z0-9+.\-]*://[^\s<>()\[\]]+|\bwww\.[^\s<>()\[\]]+|<[^>\s]+>").find_iter(line).map(|m| m.range()).collect();
    if prose == Prose::Markdown {
        skips.extend(js_regex!(r"`[^`\n]*`").find_iter(line).map(|m| m.range()));
        skips.extend(js_regex!(r"\]\([^)\n]*\)").find_iter(line).map(|m| m.range()));
        skips.extend(js_regex!(r"\[\[([^\]|\n]*)(?:\|[^\]\n]*)?\]\]").captures_iter(line).filter_map(|caps| caps.get(1)).map(|m| m.range()));
    }
    merged(skips)
}

fn touches(skips: &[Range<usize>], word: &Range<usize>) -> bool {
    let at = skips.partition_point(|s| s.end <= word.start);
    skips.get(at).is_some_and(|s| s.start < word.end)
}

pub fn prose_words(line: &str, prose: Prose, words: Vec<Range<usize>>) -> Vec<Range<usize>> {
    if words.is_empty() {
        return words;
    }
    let skips = line_skips(line, prose);
    words.into_iter().filter(|w| !touches(&skips, w)).collect()
}

pub type LineWords = Rc<[Range<usize>]>;

pub fn misspelled(text: &str, lines: &[Range<usize>], check: &mut dyn FnMut(&str) -> Option<LineWords>) -> (Vec<Range<usize>>, bool) {
    let mut found = Vec::new();
    let mut complete = true;
    for line in lines {
        let Some(words) = check(&text[line.clone()]) else {
            complete = false;
            continue;
        };
        found.extend(words.iter().map(|w| line.start + w.start..line.start + w.end));
    }
    (found, complete)
}

pub fn utf16_to_utf8(text: &str, ranges: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut map = Vec::with_capacity(text.len() + 1);
    for (at, c) in text.char_indices() {
        for _ in 0..c.len_utf16() {
            map.push(at);
        }
    }
    map.push(text.len());
    ranges.iter().filter_map(|r| Some(*map.get(r.start)?..*map.get(r.end)?)).filter(|r| r.start < r.end).collect()
}

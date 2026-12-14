use std::ops::Range;

use regex::Captures;

use crate::js;
use crate::js::js_regex;
use crate::text::UNTITLED;

pub fn heading_title(md: &str) -> String {
    let mut escaped: Vec<String> = Vec::new();
    let s = js_regex!(r"\\([!-/:-@[-`{-~])").replace_all(md, |c: &Captures<'_>| {
        escaped.push(c[1].to_owned());
        format!("\u{0}{}\u{1}", escaped.len() - 1)
    });
    let s = js_regex!(r"`([^`]+)`").replace_all(&s, "${1}");
    let s = js_regex!(r"!\[([^\]]*)\]\([^)]*\)").replace_all(&s, "${1}");
    let s = js_regex!(r"\[([^\]]+)\]\([^)]*\)").replace_all(&s, "${1}");
    let s = js_regex!(r"<[^>\n]+>").replace_all(&s, "");
    let s = without_emphasis(&s, &STRONG_OR_STRUCK);
    let s = without_emphasis(&s, &STARRED);
    let s = without_emphasis(&s, &UNDERSCORED);
    let s = s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&");
    let s = js_regex!(r"\u0000(\d+)\u0001").replace_all(&s, |c: &Captures<'_>| c[1].parse::<usize>().ok().and_then(|i| escaped.get(i)).cloned().unwrap_or_else(|| c[0].to_owned()));
    js::trim(&js::collapse_space(&s)).to_owned()
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

struct EmphasisRule {
    marks: &'static [&'static str],
    word_bounded: bool,
}

const STRONG_OR_STRUCK: EmphasisRule = EmphasisRule { marks: &["**", "~~"], word_bounded: false };
const STARRED: EmphasisRule = EmphasisRule { marks: &["*"], word_bounded: false };
const UNDERSCORED: EmphasisRule = EmphasisRule { marks: &["__", "_"], word_bounded: true };

struct Emphasis {
    inner: Range<usize>,
    prefix: Range<usize>,
    end: usize,
}

fn mark_at(t: &[char], at: usize, mark: &str) -> bool {
    t.get(at..at + mark.len()).is_some_and(|run| run.iter().copied().eq(mark.chars()))
}

fn emphasis_from(t: &[char], open: usize, mark: &str, rule: &EmphasisRule) -> Option<usize> {
    let start = open + mark.len();
    let first = *t.get(start).filter(|&&c| !js::is_space(c))?;
    let closes = |end: usize| {
        let followed_by_word = rule.word_bounded && t.get(end + mark.len()).is_some_and(|&c| is_word(c));
        !js::is_space(t[end - 1]) && mark_at(t, end, mark) && !followed_by_word
    };
    let two_units = |end: usize| end > start + 1 || first.len_utf16() == 2;
    let longer = (start + 1..=t.len()).take_while(|&end| !js::is_line_end(t[end - 1])).filter(|&end| two_units(end)).find(|&end| closes(end));
    longer.or_else(|| (first.len_utf16() == 1 && closes(start + 1)).then_some(start + 1))
}

fn emphasis_at(t: &[char], at: usize, rule: &EmphasisRule) -> Option<Emphasis> {
    let opens: Vec<usize> = if rule.word_bounded {
        let before_start = (at == 0).then_some(at);
        let after_non_word = t.get(at).filter(|&&c| !is_word(c)).map(|_| at + 1);
        before_start.into_iter().chain(after_non_word).collect()
    } else {
        vec![at]
    };
    for open in opens {
        for &mark in rule.marks {
            if !mark_at(t, open, mark) {
                continue;
            }
            if let Some(end) = emphasis_from(t, open, mark, rule) {
                return Some(Emphasis { inner: open + mark.len()..end, prefix: at..open, end: end + mark.len() });
            }
        }
    }
    None
}

fn without_emphasis(s: &str, rule: &EmphasisRule) -> String {
    let t: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut at = 0;
    while at < t.len() {
        match emphasis_at(&t, at, rule) {
            Some(found) => {
                out.extend(&t[found.prefix]);
                out.extend(&t[found.inner]);
                at = found.end;
            }
            None => {
                out.push(t[at]);
                at += 1;
            }
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Book {
    pub name: String,
    pub level: usize,
    pub pages: Vec<Page>,
}

struct Heading {
    line: usize,
    level: usize,
    text: String,
}

struct Fence {
    mark: u8,
    len: usize,
}

fn headings(lines: &[&str]) -> Vec<Heading> {
    let mut heads = Vec::new();
    let mut fence: Option<Fence> = None;
    for (i, line) in lines.iter().enumerate() {
        if let Some(f) = js_regex!(r"^ {0,3}(`{3,}|~{3,})(.*)$").captures(line) {
            let mark = f[1].as_bytes()[0];
            let len = f[1].len();
            match &fence {
                None => {
                    fence = Some(Fence { mark, len });
                    continue;
                }
                Some(open) if mark == open.mark && len >= open.len && js::trim(&f[2]).is_empty() => {
                    fence = None;
                    continue;
                }
                Some(_) => {}
            }
        }
        if fence.is_some() {
            continue;
        }
        let Some(h) = js_regex!(r"^ {0,3}(#{1,6})(?:[ \t]+(.*?))?[ \t]*$").captures(line) else { continue };
        let raw = h.get(2).map_or("", |m| m.as_str());
        let raw = js_regex!(r"[ \t]+#+$").replace(raw, "");
        let raw = js_regex!(r"^#+$").replace(&raw, "");
        heads.push(Heading { line: i, level: h[1].len(), text: heading_title(&raw) });
    }
    heads
}

fn trim_blank(lines: &[&str]) -> String {
    let blank = |l: &&str| js::trim(l).is_empty();
    let start = lines.iter().position(|l| !blank(l)).unwrap_or(lines.len());
    let end = lines.iter().rposition(|l| !blank(l)).map_or(start, |e| e + 1);
    lines[start..end.max(start)].join("\n")
}

fn or_default(text: &str, fallback: &str) -> String {
    if text.is_empty() { fallback.to_owned() } else { text.to_owned() }
}

pub fn split_at_headings(markdown: &str, fallback_name: &str) -> Book {
    let normalized = js_regex!(r"\r\n?").replace_all(markdown, "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let heads = headings(&lines);
    let mut name = js::trim(fallback_name).to_owned();
    let mut title_line = None;
    if let Some(top) = heads.iter().map(|h| h.level).min() {
        let at_top: Vec<&Heading> = heads.iter().filter(|h| h.level == top).collect();
        let first_text = lines.iter().position(|l| !js::trim(l).is_empty());
        if let [only] = at_top.as_slice()
            && Some(only.line) == first_text
        {
            if !only.text.is_empty() {
                name.clone_from(&only.text);
            }
            title_line = Some(only.line);
        }
    }
    let usable: Vec<&Heading> = heads.iter().filter(|h| Some(h.line) != title_line).collect();
    let Some(level) = usable.iter().map(|h| h.level).min() else {
        return Book { name: or_default(&name, "Book"), level: 0, pages: Vec::new() };
    };
    let cuts: Vec<&Heading> = usable.into_iter().filter(|h| h.level == level).collect();
    let mut pages = Vec::new();
    let before: Vec<&str> = lines[..cuts[0].line].iter().enumerate().filter(|&(i, _)| Some(i) != title_line).map(|(_, l)| *l).collect();
    let intro = trim_blank(&before);
    if !intro.is_empty() {
        pages.push(Page { title: "Introduction".to_owned(), body: intro });
    }
    for (k, cut) in cuts.iter().enumerate() {
        let end = cuts.get(k + 1).map_or(lines.len(), |next| next.line);
        pages.push(Page { title: or_default(&cut.text, UNTITLED), body: trim_blank(&lines[cut.line + 1..end]) });
    }
    Book { name: or_default(&name, "Book"), level, pages }
}

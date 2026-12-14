use std::borrow::Cow;

use regex::Captures;

use crate::js;
use crate::js_fancy_regex;
use crate::js_regex;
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
    let s = js_regex!(r"\*\*(\S(?:.*?\S)?)\*\*|~~(\S(?:.*?\S)?)~~").replace_all(&s, either_group);
    let s = js_regex!(r"\*(\S(?:.*?\S)?)\*").replace_all(&s, "${1}");
    let underscores = js_fancy_regex!(r"(^|\W)(?:__(\S(?:.*?\S)?)__|_(\S(?:.*?\S)?)_)(?!\w)");
    let s = underscores
        .try_replacen(&s, 0, |c: &fancy_regex::Captures<'_>| {
            let inner = c.get(2).or_else(|| c.get(3)).map_or("", |m| m.as_str());
            format!("{}{inner}", c.get(1).map_or("", |m| m.as_str()))
        })
        .unwrap_or(Cow::Borrowed(&s));
    let s = s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&");
    let s = js_regex!(r"\x{0}(\d+)\x{1}").replace_all(&s, |c: &Captures<'_>| c[1].parse::<usize>().ok().and_then(|i| escaped.get(i)).cloned().unwrap_or_default());
    js::trim(&js::collapse_space(&s)).to_owned()
}

fn either_group(c: &Captures<'_>) -> String {
    c.get(1).or_else(|| c.get(2)).map_or("", |m| m.as_str()).to_owned()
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

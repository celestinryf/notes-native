use std::borrow::Cow;

use regex::Captures;

use crate::front_matter::split_front_matter;
use crate::js;
use crate::js_regex;
use crate::math::math_as_text;

pub const UNTITLED: &str = "Untitled";
pub const SNIPPET_DEFAULT: usize = 100;
pub const MAILTO_LIMIT: usize = 1900;
pub const SPEECH_CHUNK: usize = 220;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Formulas {
    Tex,
    Skip,
}

pub fn first_line(text: &str) -> &str {
    for line in split_front_matter(text).body.split('\n') {
        let t = without_heading_marks(line);
        if !t.is_empty() {
            return t;
        }
    }
    ""
}

pub fn truncate(s: &str, max: usize) -> Cow<'_, str> {
    if s.chars().count() <= max {
        return Cow::Borrowed(s);
    }
    let kept: String = s.chars().take(max.saturating_sub(1)).collect();
    Cow::Owned(format!("{}…", js::trim_end(&kept)))
}

pub fn derive_title(title: &str, body: &str) -> String {
    let explicit = js::trim(title);
    if !explicit.is_empty() {
        return explicit.to_owned();
    }
    let from_body = first_line(body);
    if from_body.is_empty() { UNTITLED.to_owned() } else { truncate(from_body, 60).into_owned() }
}

fn without_heading_marks(line: &str) -> &str {
    js::trim(js_regex!(r"^#+\s*").find(line).map_or(line, |m| &line[m.end()..]))
}

fn is_list_item(l: &str) -> bool {
    js_regex!(r"^([-*+]|\d+[.)])\s").is_match(l)
}

pub fn snippet(title: &str, body: &str, max: usize) -> String {
    let max = if max == 0 { SNIPPET_DEFAULT } else { max };
    let body = js::prefix16(split_front_matter(body).body, 600.max(max * 8));
    let title = js::trim(title);
    let lines: Vec<&str> = js::lines(body).map(js::trim).filter(|l| !l.is_empty()).collect();
    let first = lines.first().copied().unwrap_or("");
    let repeats_title = !title.is_empty() && without_heading_marks(first) == title;
    let skip_first = !lines.is_empty() && ((title.is_empty() && !first.starts_with("```")) || repeats_title);
    let kept = &lines[usize::from(skip_first)..];
    let prose: Vec<&str> = kept.iter().copied().filter(|l| !js_regex!(r"^#{1,6}\s").is_match(l)).collect();
    let shown = if prose.is_empty() { kept.to_vec() } else { prose };
    let listed: Vec<Cow<'_, str>> = shown
        .iter()
        .enumerate()
        .map(|(i, &l)| {
            let next = shown.get(i + 1).copied().unwrap_or("");
            if is_list_item(l) && is_list_item(next) && !js_regex!(r"[.,;:!?]$").is_match(l) { Cow::Owned(format!("{l},")) } else { Cow::Borrowed(l) }
        })
        .collect();
    let plain = plain_text_from_markdown(&listed.join("\n"), Formulas::Tex);
    let plain = js_regex!(r"\bcode block omitted\.\s*").replace_all(&plain, "");
    let plain = js::collapse_space(&plain);
    truncate(js::trim(&plain), max).into_owned()
}

pub fn tag_words(input: &str) -> impl Iterator<Item = &str> {
    js_regex!(r"[,\s]+").split(input).filter(|w| !w.is_empty())
}

pub fn parse_tags(input: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in tag_words(input) {
        let t = js::trim(raw.trim_start_matches('#')).to_lowercase();
        if !t.is_empty() && !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

pub fn parse_tag_list<S: AsRef<str>>(items: &[S]) -> Vec<String> {
    parse_tags(&items.iter().map(AsRef::as_ref).collect::<Vec<_>>().join(","))
}

pub fn toggle_task_at(body: &str, index: usize) -> String {
    let task = js_regex!(r"^(\s*(?:[-*+]|\d+[.)])\s+)\[( |x|X)\]");
    let mut lines: Vec<Cow<'_, str>> = body.split('\n').map(Cow::Borrowed).collect();
    let mut seen = 0;
    for line in &mut lines {
        let Some(m) = task.captures(line) else { continue };
        if seen == index {
            let checked = m[2].eq_ignore_ascii_case("x");
            let replaced = format!("{}{}{}", &m[1], if checked { "[ ]" } else { "[x]" }, &line[m[0].len()..]);
            *line = Cow::Owned(replaced);
            return lines.join("\n");
        }
        seen += 1;
    }
    body.to_owned()
}

pub fn count_words(text: &str) -> usize {
    js::words(text).count()
}

pub fn count_lines(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    let t = text.strip_suffix('\n').map_or(text, |t| t.strip_suffix('\r').unwrap_or(t));
    js::lines(t).count()
}

pub fn plain_text_from_markdown(md: &str, formulas: Formulas) -> String {
    let s = md.replace("\r\n", "\n");
    let s = js_regex!(r"```[\s\S]*?```").replace_all(&s, " code block omitted. ");
    let s = math_as_text(&s, formulas == Formulas::Tex);
    let s = js_regex!(r"`([^`\n]+)`").replace_all(&s, "${1}");
    let s = js_regex!(r"!\[([^\]]*)\]\([^)]*\)").replace_all(&s, |c: &Captures<'_>| if c[1].is_empty() { String::new() } else { format!("{}. ", &c[1]) });
    let s = js_regex!(r"\[([^\]]+)\]\([^)]*\)").replace_all(&s, "${1}");
    let s = js_regex!(r"^[ \t]{0,3}#{1,6}[ \t]+(.*?)[ \t]*$", "m").replace_all(&s, |c: &Captures<'_>| {
        let h = &c[1];
        if js_regex!(r"[.!?:;]$").is_match(h) { h.to_owned() } else { format!("{h}.") }
    });
    let s = js_regex!(r"^\s*[-*+]\s+\[[ xX]\]\s+", "m").replace_all(&s, "");
    let s = js_regex!(r"^\s*[-*+]\s+", "m").replace_all(&s, "");
    let s = js_regex!(r"^\s*\d+[.)]\s+", "m").replace_all(&s, "");
    let s = js_regex!(r"^\s*>\s?", "m").replace_all(&s, "");
    let s = js_regex!(r"^\s*(?:-\s*(?:-\s*){2,}|\*\s*(?:\*\s*){2,}|_\s*(?:_\s*){2,})$", "m").replace_all(&s, "");
    let s = s.replace('|', " ");
    let s = strip_paired(&s, &["**", "__"]);
    let s = strip_paired(&s, &["*", "_"]);
    let s = strip_paired(&s, &["~~"]);
    let s = js_regex!(r"<[^>\n]+>").replace_all(&s, "");
    let s = s.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
    let s = js_regex!(r"[ \t]+").replace_all(&s, " ");
    let s = js_regex!(r"\n{3,}").replace_all(&s, "\n\n");
    js::trim(&s).to_owned()
}

pub fn strip_paired(s: &str, marks: &[&str]) -> String {
    let mut out = String::with_capacity(s.len());
    let mut at = 0;
    'scan: while at < s.len() {
        for mark in marks {
            if !s[at..].starts_with(mark) {
                continue;
            }
            let open_end = at + mark.len();
            let line_end = s[open_end..].find(js::is_line_end).map_or(s.len(), |i| open_end + i);
            if let Some(close) = s[open_end..line_end].find(mark) {
                out.push_str(&s[open_end..open_end + close]);
                at = open_end + close + mark.len();
                continue 'scan;
            }
        }
        let c = s[at..].chars().next().unwrap_or_default();
        out.push(c);
        at += c.len_utf8();
    }
    out
}

pub fn speech_chunks(text: &str, max: usize) -> Vec<String> {
    let max = if max == 0 { SPEECH_CHUNK } else { max };
    let mut out = Vec::new();
    for para in js_regex!(r"\n+").split(text) {
        let mut cur = String::new();
        for found in js_regex!(r#"[^.!?]+[.!?]+["')\]]*\s*|[^.!?]+$"#).find_iter(para) {
            let s = js::trim(found.as_str());
            if s.is_empty() {
                continue;
            }
            if js::len16(s) > max {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                out.extend(js::chunks16(s, max).into_iter().map(str::to_owned));
                continue;
            }
            let joined = format!("{cur} {s}");
            if js::len16(js::trim(&joined)) > max && !cur.is_empty() {
                out.push(std::mem::replace(&mut cur, s.to_owned()));
            } else {
                cur = js::trim(&joined).to_owned();
            }
        }
        let rest = js::trim(&cur);
        if !rest.is_empty() {
            out.push(rest.to_owned());
        }
    }
    out
}

pub fn note_to_markdown(title: &str, body: &str, tags: &[String]) -> String {
    let title = derive_title(title, body);
    let tags = if tags.is_empty() { String::new() } else { format!("\n\nTags: {}", tags.iter().map(|t| format!("#{t}")).collect::<Vec<_>>().join(" ")) };
    format!("# {title}\n\n{}{tags}\n", js::trim_end(body))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedNote {
    pub title: String,
    pub body: String,
    pub tags: Vec<String>,
}

pub fn markdown_to_note(filename: &str, content: &str) -> ImportedNote {
    let text = content.replace("\r\n", "\n");
    let mut title = js::trim(&js_regex!(r"\.(md|markdown|txt)$", "i").replace(filename, "")).to_owned();
    let mut body = text.as_str();
    if let Some(m) = js_regex!(r"^#\s+(.+)\n+").captures(&text) {
        title = js::trim(&m[1]).to_owned();
        body = &text[m[0].len()..];
    }
    let mut tags = Vec::new();
    let body = js_regex!(r"\n*Tags:\s*((?:#[\p{L}\p{N}_-]+\s*)+)\s*$", "i").replace(body, |c: &Captures<'_>| {
        tags.extend(parse_tags(&c[1]));
        String::new()
    });
    ImportedNote { title, body: js::trim_end(&body).to_owned(), tags }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mailto {
    pub url: String,
    pub truncated: bool,
}

pub fn mailto_for(title: &str, body: &str, limit: usize) -> Mailto {
    let limit = if limit == 0 { MAILTO_LIMIT } else { limit };
    let subject = truncate(&derive_title(title, body), 120).into_owned();
    let notice = "\n\n[Truncated for email. Share the full note as a PDF or Markdown file.]";
    let head = format!("mailto:?subject={}&body=", js::encode_uri_component(&subject));
    let full = format!("{head}{}", js::encode_uri_component(body));
    if full.len() <= limit {
        return Mailto { url: full, truncated: false };
    }
    let points: Vec<(usize, char)> = body.char_indices().collect();
    let budget = limit.saturating_sub(head.len() + js::encode_uri_component(notice).len());
    let prefix = |n: usize| points.get(n).map_or(body, |&(at, _)| &body[..at]);
    let (mut lo, mut hi) = (0, points.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if js::encode_uri_component(prefix(mid)).len() <= budget {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    Mailto { url: format!("{head}{}", js::encode_uri_component(&format!("{}{notice}", prefix(lo)))), truncated: true }
}

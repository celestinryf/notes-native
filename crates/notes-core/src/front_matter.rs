pub use crate::files::is_markdown_path;

use crate::files::FileKind;
use crate::js;
use crate::js_regex;
use crate::text::{parse_tag_list, parse_tags, tag_words};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontMatterBlock {
    pub open: String,
    pub inner: Vec<String>,
    pub close: String,
    pub trailing: String,
    pub nl: String,
    pub length: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Split<'a> {
    pub front: &'a str,
    pub body: &'a str,
}

struct Lines<'a> {
    s: &'a str,
    at: usize,
}

struct Line<'a> {
    line: &'a str,
    end: &'a str,
}

impl<'a> Lines<'a> {
    fn next_line(&mut self) -> Option<Line<'a>> {
        if self.at >= self.s.len() {
            return None;
        }
        let rest = &self.s[self.at..];
        let item = match rest.find('\n') {
            None => {
                self.at = self.s.len();
                Line { line: rest, end: "" }
            }
            Some(nl) => {
                self.at += nl + 1;
                if nl > 0 && rest.as_bytes()[nl - 1] == b'\r' { Line { line: &rest[..nl - 1], end: "\r\n" } } else { Line { line: &rest[..nl], end: "\n" } }
            }
        };
        Some(item)
    }
}

fn is_fence(line: &str) -> bool {
    line.strip_prefix("---").is_some_and(|rest| rest.bytes().all(|c| c == b' ' || c == b'\t'))
}

fn starts_with_space(l: &str) -> bool {
    l.chars().next().is_some_and(js::is_space)
}

fn is_list_dash(l: &str) -> bool {
    l.strip_prefix('-').is_some_and(|rest| rest.is_empty() || starts_with_space(rest))
}

pub fn yaml_key_line(line: &str) -> Option<(&str, Option<&str>)> {
    let caps = js_regex!(r"^([^\s#:-][^:]*?|-[^\s:][^:]*?)[ \t]*:(?:[ \t]+(.*)|[ \t]*)$").captures(line)?;
    Some((caps.get(1)?.as_str(), caps.get(2).map(|m| m.as_str())))
}

fn looks_like_yaml(lines: &[String]) -> bool {
    lines.iter().all(|l| js::trim(l).is_empty() || starts_with_space(l) || l.starts_with('#') || is_list_dash(l) || yaml_key_line(l).is_some())
}

pub fn read_front_matter(s: &str) -> Option<FrontMatterBlock> {
    if !s.starts_with("---") {
        return None;
    }
    let mut lines = Lines { s, at: 0 };
    let first = lines.next_line()?;
    if !is_fence(first.line) || first.end.is_empty() {
        return None;
    }
    let mut inner = Vec::new();
    let close = loop {
        let l = lines.next_line()?;
        if is_fence(l.line) {
            break l;
        }
        inner.push(l.line.to_owned());
    };
    if !looks_like_yaml(&inner) {
        return None;
    }
    let mut length = lines.at;
    let mut trailing = String::new();
    while let Some(l) = lines.next_line() {
        if !js::trim(l.line).is_empty() || l.end.is_empty() {
            break;
        }
        trailing.push_str(l.line);
        trailing.push_str(l.end);
        length = lines.at;
    }
    Some(FrontMatterBlock { open: format!("{}{}", first.line, first.end), inner, close: format!("{}{}", close.line, close.end), trailing, nl: first.end.to_owned(), length })
}

pub fn front_matter_text(b: &FrontMatterBlock) -> String {
    let mut out = b.open.clone();
    for l in &b.inner {
        out.push_str(l);
        out.push_str(&b.nl);
    }
    out.push_str(&b.close);
    out.push_str(&b.trailing);
    out
}

pub fn split_front_matter(s: &str) -> Split<'_> {
    match read_front_matter(s) {
        Some(b) => Split { front: &s[..b.length], body: &s[b.length..] },
        None => Split { front: "", body: s },
    }
}

const TAG_KEYS: [&str; 2] = ["tags", "tag"];

pub fn file_keeps_tags(vault_id: Option<&str>, file_kind: Option<FileKind>, file_path: Option<&str>) -> bool {
    vault_id.is_some_and(|v| !v.is_empty()) && file_kind == Some(FileKind::Text) && file_path.is_some_and(is_markdown_path)
}

fn strip_comment(value: &str) -> &str {
    let mut quote = None;
    let mut prev = None;
    for (at, c) in value.char_indices() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
        } else if c == '"' || c == '\'' {
            quote = Some(c);
        } else if c == '#' && prev.is_none_or(js::is_space) {
            return &value[..at];
        }
        prev = Some(c);
    }
    value
}

fn unquote(raw: &str) -> String {
    let s = js::trim(raw);
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        return serde_json::from_str::<String>(s).unwrap_or_else(|_| s[1..s.len() - 1].to_owned());
    }
    if s.len() >= 2 && s.starts_with('\'') && s.ends_with('\'') {
        return s[1..s.len() - 1].replace("''", "'");
    }
    s.to_owned()
}

fn split_flow(inside: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut quote = None;
    let mut cur = String::new();
    for c in inside.chars() {
        if let Some(q) = quote {
            cur.push(c);
            if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => {
                quote = Some(c);
                cur.push(c);
            }
            ',' => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out.iter().map(|v| unquote(v)).filter(|v| !v.is_empty()).collect()
}

struct KeyRange {
    start: usize,
    end: usize,
    inline: String,
}

fn key_range(inner: &[String], names: &[&str]) -> Option<KeyRange> {
    for (i, line) in inner.iter().enumerate() {
        let Some((name, value)) = yaml_key_line(line) else { continue };
        if !names.contains(&unquote(name).to_lowercase().as_str()) {
            continue;
        }
        let mut end = i + 1;
        for (j, l) in inner.iter().enumerate().skip(i + 1) {
            if js::trim(l).is_empty() {
                continue;
            }
            if starts_with_space(l) || is_list_dash(l) {
                end = j + 1;
                continue;
            }
            break;
        }
        return Some(KeyRange { start: i, end, inline: value.unwrap_or("").to_owned() });
    }
    None
}

fn range_values(inner: &[String], r: &KeyRange) -> Vec<String> {
    let inline = js::trim(strip_comment(&r.inline));
    let rest = &inner[r.start + 1..r.end];
    if inline.starts_with('[') {
        let joined = std::iter::once(inline).chain(rest.iter().map(|l| js::trim(strip_comment(l)))).collect::<Vec<_>>().join(" ");
        let close = joined.rfind(']').unwrap_or(joined.len());
        return split_flow(&joined[1..close.max(1)]);
    }
    if !inline.is_empty() {
        return tag_words(&unquote(inline)).map(str::to_owned).collect();
    }
    rest.iter().filter_map(|l| js_regex!(r"^\s*-\s*(.*)$").captures(l)).map(|m| unquote(strip_comment(m.get(1).map_or("", |v| v.as_str())))).filter(|v| !v.is_empty()).collect()
}

pub fn front_matter_tags(text: &str) -> Vec<String> {
    let Some(b) = read_front_matter(text) else { return Vec::new() };
    key_range(&b.inner, &TAG_KEYS).map_or_else(Vec::new, |r| parse_tag_list(&range_values(&b.inner, &r)))
}

pub fn without_code(text: &str) -> String {
    let fenced = js_regex!(r"```[\s\S]*?(?:```|$)|~~~[\s\S]*?(?:~~~|$)").replace_all(text, " ");
    js_regex!(r"`[^`\n]*`").replace_all(&fenced, " ").into_owned()
}

pub fn inline_tags(text: &str) -> Vec<String> {
    let body = without_code(split_front_matter(text).body);
    let found: Vec<String> = js_regex!(r"(^|\s)#([\p{L}\p{N}_\-/]+)")
        .captures_iter(&body)
        .filter_map(|m| {
            let tag = m.get(2)?.as_str().trim_end_matches(['/', '-']);
            let numeric = tag.chars().all(|c| c.is_ascii_digit() || matches!(c, '/' | '_' | '-'));
            (!tag.is_empty() && !numeric).then(|| tag.to_owned())
        })
        .collect();
    parse_tag_list(&found)
}

pub fn note_tags(text: &str) -> Vec<String> {
    let mut all = front_matter_tags(text);
    all.extend(inline_tags(text));
    parse_tag_list(&all)
}

fn yaml_scalar(tag: &str) -> String {
    let plain = js_regex!(r"^[\p{L}\p{N}_][\p{L}\p{N}_\-/.]*$").is_match(tag)
        && !js_regex!(r"^(true|false|yes|no|on|off|null|~|y|n)$", "i").is_match(tag)
        && !tag.chars().all(|c| c.is_ascii_digit() || c == '.');
    if plain { tag.to_owned() } else { serde_json::to_string(tag).unwrap_or_else(|_| format!("\"{tag}\"")) }
}

pub fn set_note_tags(s: &str, wanted: &[String]) -> String {
    let inline: Vec<String> = inline_tags(s);
    let b = read_front_matter(s);
    let range = b.as_ref().and_then(|b| key_range(&b.inner, &TAG_KEYS));
    let mut spelled: Vec<(String, String)> = Vec::new();
    let current = match (&b, &range) {
        (Some(b), Some(r)) => {
            let values = range_values(&b.inner, r);
            for v in &values {
                if let Some(t) = parse_tags(v).into_iter().next()
                    && !spelled.iter().any(|(k, _)| *k == t)
                {
                    spelled.push((t, v.trim_start_matches('#').to_owned()));
                }
            }
            parse_tag_list(&values)
        }
        _ => Vec::new(),
    };
    let keep: Vec<String> =
        parse_tag_list(wanted).into_iter().filter(|t| !inline.contains(t)).map(|t| spelled.iter().find(|(k, _)| *k == t).map_or(t, |(_, v)| v.clone())).collect();
    if parse_tag_list(&keep).join(",") == current.join(",") {
        return s.to_owned();
    }
    let nl = b.as_ref().map_or(if s.contains("\r\n") { "\r\n" } else { "\n" }, |b| b.nl.as_str());
    let flow = range.as_ref().is_some_and(|r| js::trim(strip_comment(&r.inline)).starts_with('['));
    let name = match (&b, &range) {
        (Some(b), Some(r)) => yaml_key_line(&b.inner[r.start]).map_or("tags", |(n, _)| n).to_owned(),
        _ => "tags".to_owned(),
    };
    let lines: Vec<String> = if keep.is_empty() {
        Vec::new()
    } else if flow {
        vec![format!("{name}: [{}]", keep.iter().map(|t| yaml_scalar(t)).collect::<Vec<_>>().join(", "))]
    } else {
        std::iter::once(format!("{name}:")).chain(keep.iter().map(|t| format!("  - {}", yaml_scalar(t)))).collect()
    };
    let Some(b) = b else {
        return format!("---{nl}{}{nl}---{nl}{s}", lines.join(nl));
    };
    let mut inner = b.inner.clone();
    match &range {
        Some(r) => {
            inner.splice(r.start..r.end, lines);
        }
        None => inner.extend(lines),
    }
    let body = &s[b.length..];
    if !inner.iter().any(|l| !js::trim(l).is_empty()) {
        return body.to_owned();
    }
    front_matter_text(&FrontMatterBlock { inner, ..b }) + body
}
